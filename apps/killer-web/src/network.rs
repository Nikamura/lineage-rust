use crate::protocol::{Game, Login, LoginUpdate};
use killer_world::session::SessionEvent;
use killer_world::NetCommand;
use serde_json::{Value, json};

/// How the login server turned somebody away.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused {
    pub code: Option<u8>,
    pub blocked: Option<(Option<u32>,Vec<String>)>,
}

#[derive(Default)]
pub struct Network {
    login: Option<Login>,
    game: Option<Game>,
    account: String,
    pub events: Vec<SessionEvent>,
    pub servers: Vec<l2_net::login::GameServer>,
    pub notice: Option<l2_net::login::LoginNotice>,
    pub card: Option<i32>,
    pub card_event: Option<(i32,i8,bool)>,
    pub outgoing: Vec<Vec<u8>>,
    pub entered: bool,
    pub disconnect_pending: bool,
    /// Watching somebody else play (`Game::replaying`).
    pub spectating: bool,
    refused: Option<Refused>,
}

impl Network {
    pub fn start(&mut self,account: String,password: &str) -> Result<(),String> {
        let login=Login::new(&account,password)?;
        *self=Self {login:Some(login),account,..Default::default()};
        Ok(())
    }

    pub fn spectate(&mut self) {
        *self=Self {game:Some(Game::replaying(crate::protocol::chronicle())),spectating:true,..Default::default()};
    }

    /// Ends the connection. Why the login was refused stays known until `take_refused`.
    pub fn disconnect(&mut self) {
        let refused=self.take_refused();
        *self=Self {refused,..Default::default()};
    }

    pub fn take_refused(&mut self) -> Option<Refused> {
        if let Some(login)=&mut self.login {
            let (code,blocked)=(login.refusal.take(),login.blocked.take());
            if code.is_some() || blocked.is_some() {
                self.refused=Some(Refused {code,blocked});
            }
        }
        self.refused.take()
    }

    pub fn login_receive(&mut self,bytes: &[u8]) -> Result<Value,String> {
        let updates=self.login.as_mut().ok_or("login not started")?.receive(bytes)?;
        let mut result=json!({"outgoing":[],"servers":null,"connectGame":false,"notice":false});
        for update in updates {
            match update {
                LoginUpdate::Send(bytes)=>self.outgoing.push(bytes),
                LoginUpdate::Notice(notice)=>{result["notice"]=json!(true);self.notice=Some(notice);},
                LoginUpdate::Card {card_id,position,retry}=>{self.card=Some(card_id);self.card_event=Some((card_id,position,retry));}
                LoginUpdate::Servers(servers)=>{result["servers"]=json!(true);self.servers=servers;},
                LoginUpdate::Authorized(auth)=>{
                    self.game=Some(Game::new(std::mem::take(&mut self.account),auth));
                    self.login=None;
                    result["connectGame"]=json!(true);
                }
            }
        }
        result["outgoing"]=json!(std::mem::take(&mut self.outgoing));
        Ok(result)
    }

    pub fn accept_notice(&mut self) -> Result<Vec<u8>,String> {
        self.login.as_mut().ok_or("login not started")?.accept_notice()
    }

    pub fn card_answer(&mut self,card_id: i32,value: i32) -> Result<Vec<u8>,String> {
        self.login.as_mut().ok_or("login not started")?.card_answer(card_id,value)
    }

    pub fn choose_server(&mut self,id: u8) -> Result<Vec<u8>,String> {
        self.login.as_mut().ok_or("login not started")?.choose(id)
    }

    pub fn start_game(&mut self) -> Result<Vec<u8>,String> {
        self.game.as_mut().ok_or("game not authorized")?.start()
    }

    pub fn receive_game(&mut self,bytes: &[u8]) -> Result<Value,String> {
        let update=self.game.as_mut().ok_or("game not authorized")?.receive(bytes)?;
        self.outgoing.extend(update.outgoing);
        let mut result=json!({"characters":null,"entered":false});
        for event in update.events {
            match &event {
                SessionEvent::Characters(characters)=>result["characters"]=json!(characters.iter().enumerate().map(|(slot,character)|json!({"slot":slot,"name":character.name,"level":character.level,"class":character.class_id,"deleted":character.delete_days!=0})).collect::<Vec<_>>()),
                SessionEvent::UserInfo(_)=>{self.entered=true;result["entered"]=json!(true)},
                SessionEvent::Refused(reason)=>return Err(reason.clone()),
                SessionEvent::ServerClosed if self.entered=>self.disconnect_pending=true,
                SessionEvent::ServerClosed | SessionEvent::LeftWorld=>return Err("connection closed by the server".into()),
                _=>{},
            }
            self.events.push(event);
        }
        Ok(result)
    }

    pub fn command(&mut self,command: NetCommand) -> Result<(),String> {
        if let Some(game)=&mut self.game && let Some(bytes)=game.command(command)? {self.outgoing.push(bytes);}
        Ok(())
    }

    pub fn drain(&mut self) -> Vec<Vec<u8>> {std::mem::take(&mut self.outgoing)}
}

#[cfg(test)]
mod tests {
    use super::*;
    use l2_net::login::LoginCipher;
    use l2_net::transport::frame::encode;

    /// A login whose account and password the server is about to judge.
    fn asking() -> Network {
        let login=Login::new_for(l2_dat::Chronicle::C4,"tilda","secret").unwrap();
        let mut network=Network {login:Some(login),account:"tilda".into(),..Default::default()};
        network.login_receive(&encode(&[0;9])).unwrap();
        network
    }

    fn answer(network: &mut Network,body: &[u8]) -> Result<Value,String> {network.login_receive(&encode(&LoginCipher::c4().seal(body)))}

    #[test]
    fn a_refusal_outlives_the_connection_it_came_with() {
        let mut network=asking();
        assert!(answer(&mut network,&[1,3]).is_err());
        network.disconnect();
        assert_eq!(network.take_refused(),Some(Refused {code:Some(3),blocked:None}));
        assert_eq!(network.take_refused(),None,"told once");
    }

    #[test]
    fn a_blocked_account_outlives_the_connection_too() {
        let mut network=asking();
        assert!(answer(&mut network,&[2,0x20,0,0,0]).is_err());
        network.disconnect();
        assert_eq!(network.take_refused().unwrap().blocked,Some((Some(0x20),Vec::new())));
    }

    #[test]
    fn a_lost_connection_and_the_next_login_leave_no_refusal() {
        let mut network=asking();
        network.disconnect();
        assert_eq!(network.take_refused(),None);
        let mut network=asking();
        assert!(answer(&mut network,&[1,3]).is_err());
        network.disconnect();
        network.start("tilda".into(),"other").unwrap();
        assert_eq!(network.take_refused(),None);
    }
}
