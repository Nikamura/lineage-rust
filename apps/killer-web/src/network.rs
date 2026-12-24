use crate::protocol::{Game, Login, LoginUpdate};
use killer_world::session::SessionEvent;
use killer_world::{NetCommand, WorldEvent};
use serde_json::{Value, json};

/// "Another person has logged in with the same account."
const LOGGED_IN_ELSEWHERE: i32 = 421;
const ACCOUNT_IN_USE: u8 = 7;

/// How the login server turned somebody away.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused {
    pub code: Option<u8>,
    pub blocked: Option<(Option<u32>,Vec<String>)>,
    /// The account was let in and only the game server had no place, so asking again with the same login is fine.
    pub only_by_the_game_server: bool,
}

impl Refused {
    /// Somebody plays with this account, maybe the player's own lost session. The password was right.
    pub fn in_use(&self) -> bool {self.code==Some(ACCOUNT_IN_USE) && !self.only_by_the_game_server}
}

/// Where somebody goes back to after a lost connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub server: u8,
    pub character: String,
    /// The play key of the lost session, the only one that the way back may end.
    pub session: [u32;2],
}

/// What the server list says about going back.
#[derive(Debug, PartialEq, Eq)]
pub enum WayBack {
    Open,
    NotYet,
}

/// The names of the commands that were held back, and how often.
#[derive(Default)]
pub struct Withheld(pub std::collections::BTreeMap<String,u32>);

impl Withheld {
    pub fn note(&mut self, command: &impl std::fmt::Debug) {
        *self.0.entry(format!("{command:?}").split([' ','{','(']).next().unwrap_or_default().into()).or_default()+=1;
    }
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
    /// Commands that something made for the server while watching. None has left (`command`), and none should be made.
    pub withheld: Withheld,
    refused: Option<Refused>,
    server: Option<u8>,
    character: Option<String>,
    /// The server sent this player away. Coming back by itself would throw out whoever logged in on another device.
    dismissed: bool,
    /// The player asked to leave the world and the server hasn't answered.
    leaving: bool,
    session: Option<[u32;2]>,
}

impl Network {
    pub fn start(&mut self,account: String,password: &str) -> Result<(),String> {
        let login=Login::new(&account,password)?;
        *self=Self {login:Some(login),account,..Default::default()};
        Ok(())
    }

    pub fn spectate(&mut self) {
        // What was held back counts on over all channels.
        let withheld=std::mem::take(&mut self.withheld);
        *self=Self {game:Some(Game::replaying(crate::protocol::chronicle())),spectating:true,withheld,..Default::default()};
    }

    /// Ends the connection. Why the login was refused stays known until `take_refused`.
    pub fn disconnect(&mut self) {
        let refused=self.take_refused();
        *self=Self {refused,..Default::default()};
    }

    /// For a refusal that is told to the player later.
    pub fn put_back(&mut self,refused: Option<Refused>) {self.refused=refused;}

    pub fn take_refused(&mut self) -> Option<Refused> {
        if let Some(login)=&mut self.login {
            let (code,blocked)=(login.refusal.take(),login.blocked.take());
            if code.is_some() || blocked.is_some() {
                self.refused=Some(Refused {code,blocked,only_by_the_game_server:login.was_let_in()});
            }
        }
        self.refused.take()
    }

    /// Where the player goes back to if the connection is lost now. Nowhere before they are in the world, or after the
    /// server sent them away.
    pub fn place(&self) -> Option<Place> {
        if self.spectating || self.dismissed || self.leaving || !self.entered {return None;}
        Some(Place {server:self.server?,character:self.character.clone()?,session:self.session?})
    }

    /// Asks for the server the player was on, if it is open again.
    pub fn go_back(&mut self,place: &Place) -> Result<WayBack,String> {
        if !self.servers.iter().any(|server|server.id==place.server && server.online) {return Ok(WayBack::NotYet);}
        let bytes=self.choose_server(place.server)?;
        self.outgoing.push(bytes);
        Ok(WayBack::Open)
    }

    /// Logs in again by itself after a lost connection.
    pub fn start_return(&mut self,account: String,password: &str,place: &Place) -> Result<(),String> {
        self.start(account,password)?;
        if let Some(login)=&mut self.login {login.returning(place.session);}
        Ok(())
    }

    /// The play key of this connection, once it has one.
    pub fn session(&self) -> Option<[u32;2]> {self.session}

    /// Whether the server has the password and didn't get to say if it is right.
    pub fn unjudged(&self) -> bool {self.login.as_ref().is_some_and(Login::waits_for_verdict)}

    pub fn sent_away(&self) -> bool {self.dismissed}

    /// Reads what arrived before the connection was lost and nobody has looked at, for word that the player was sent away.
    pub fn overhear(&mut self,bytes: &[u8]) {
        if let Err(reason)=self.receive_game(bytes) {log::debug!("after the lost connection: {reason}");}
    }

    /// Takes the refusal, if there is one, and has the saved login forgotten.
    pub fn forget_refused(&mut self,forget: impl FnOnce()) -> Option<Refused> {
        let refused=self.take_refused()?;
        forget();
        Some(refused)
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
                    self.server=Some(auth.server.id);
                    self.session=Some(auth.play_key);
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
                SessionEvent::UserInfo(info)=>{self.entered=true;self.character=Some(info.name.clone());result["entered"]=json!(true)},
                SessionEvent::Refused(reason)=>return Err(reason.clone()),
                SessionEvent::World(WorldEvent::SystemMessage(message)) if message.id==LOGGED_IN_ELSEWHERE=>self.dismissed=true,
                SessionEvent::ServerClosed if self.entered=>{self.disconnect_pending=true;if self.place().is_some() {result["closing"]=json!(true);}},
                // The character screen follows, and a connection lost there leads to the login screen.
                SessionEvent::RestartResponse(response)=>{self.leaving=false;if response.result!=0 {self.entered=false;}},
                SessionEvent::World(WorldEvent::ActionFailed(_))=>self.leaving=false,
                SessionEvent::LeftWorld=>{self.dismissed=true;return Err("connection closed by the server".into());}
                SessionEvent::ServerClosed=>return Err("connection closed by the server".into()),
                _=>{},
            }
            self.events.push(event);
        }
        Ok(result)
    }

    pub fn command(&mut self,command: NetCommand) -> Result<(),String> {
        // Whoever watches has nobody to tell anything.
        if self.spectating {self.withheld.note(&command);return Ok(());}
        if matches!(command,NetCommand::Restart | NetCommand::Logout | NetCommand::Shutdown) {self.leaving=true;}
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

    const PLACE: fn() -> Place=||Place {server:1,character:"Tilda".into(),session:[3,4]};

    /// A login whose account and password the server is about to judge.
    fn asking() -> Network {
        let login=Login::new_for(l2_dat::Chronicle::C4,"tilda","secret").unwrap();
        let mut network=Network {login:Some(login),account:"tilda".into(),..Default::default()};
        network.login_receive(&encode(&[0;9])).unwrap();
        network
    }

    fn answer(network: &mut Network,body: &[u8]) -> Result<Value,String> {network.login_receive(&encode(&LoginCipher::c4().seal(body)))}

    fn let_in(network: &mut Network,online: bool) {
        answer(network,&[3,1,0,0,0,2,0,0,0]).unwrap();
        network.accept_notice().unwrap();
        let mut list=vec![4,1,1,1,127,0,0,1];
        list.extend(7777u32.to_le_bytes());
        list.extend([0,1,3,0,9,0,u8::from(online),0,0,0,0,0]);
        answer(network,&list).unwrap();
    }

    #[test]
    fn a_viewer_tells_the_server_nothing() {
        let mut network=Network::default();
        network.spectate();
        for command in [NetCommand::Appearing,NetCommand::TargetUnselect,NetCommand::RequestItemList,NetCommand::Validate {position:[1,2,3],heading:0},NetCommand::Logout] {
            network.command(command).unwrap();
        }
        assert!(network.drain().is_empty() && !network.leaving);
        assert!(network.withheld.0.keys().eq(["Appearing","Logout","RequestItemList","TargetUnselect","Validate"]));
        network.spectate();
        assert_eq!(network.withheld.0.len(),5,"another channel goes on counting");
    }

    #[test]
    fn a_refusal_outlives_the_connection_it_came_with() {
        let mut network=asking();
        assert!(answer(&mut network,&[1,3]).is_err());
        network.disconnect();
        assert_eq!(network.take_refused(),Some(Refused {code:Some(3),blocked:None,only_by_the_game_server:false}));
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

    #[test]
    fn a_full_game_server_is_no_verdict_on_the_login() {
        let mut network=asking();
        let_in(&mut network,true);
        assert_eq!(network.go_back(&PLACE()).unwrap(),WayBack::Open);
        assert_eq!(network.drain().len(),1);
        assert!(answer(&mut network,&[6,0x0f]).is_err());
        network.disconnect();
        assert!(network.take_refused().unwrap().only_by_the_game_server);
    }

    #[test]
    fn nobody_goes_back_to_a_server_that_is_still_down() {
        let mut network=asking();
        let_in(&mut network,false);
        assert_eq!(network.go_back(&PLACE()).unwrap(),WayBack::NotYet);
        assert!(network.drain().is_empty());
    }

    fn playing() -> Network {
        let auth=l2_net::login::Authorization {login_key:[1,2],play_key:[3,4],server:l2_net::login::GameServer {id:1,ip:[127,0,0,1],port:7777,players:0,max_players:0,online:true,extra:Default::default()}};
        let mut game=Game::new_for(l2_dat::Chronicle::Interlude,"tilda".into(),auth);
        game.start().unwrap();
        game.command(NetCommand::Select(0)).unwrap();
        Network {game:Some(game),server:Some(1),session:Some([3,4]),character:Some("Tilda".into()),entered:true,..Default::default()}
    }

    #[test]
    fn only_somebody_in_the_world_goes_back() {
        assert_eq!(playing().place(),Some(PLACE()));
        assert_eq!(Network {entered:false,..playing()}.place(),None);
        assert_eq!(Network {spectating:true,..playing()}.place(),None);
        assert_eq!(asking().place(),None);
    }

    #[test]
    fn a_restart_is_announced_and_the_player_may_go_back() {
        let mut network=playing();
        network.receive_game(&encode(&[0x26])).unwrap();
        assert!(network.disconnect_pending);
        assert_eq!(network.place(),Some(PLACE()));
    }

    #[test]
    fn a_login_on_another_device_keeps_this_one_out() {
        let mut network=playing();
        let mut message=vec![0x64];
        message.extend(LOGGED_IN_ELSEWHERE.to_le_bytes());
        message.extend(0i32.to_le_bytes());
        network.receive_game(&encode(&message)).unwrap();
        assert_eq!(network.place(),None);
    }

    #[test]
    fn a_kick_ends_the_game_with_an_error() {
        let mut network=playing();
        assert!(network.receive_game(&encode(&[0x7e])).is_err());
        assert_eq!(network.place(),None);
    }

    #[test]
    fn word_of_being_sent_away_counts_when_it_waited_for_the_world_to_load() {
        let mut kicked=playing();
        kicked.overhear(&encode(&[0x7e]));
        assert!(kicked.sent_away());
        let mut restarted=playing();
        restarted.overhear(&encode(&[0x26]));
        assert_eq!(restarted.place(),Some(PLACE()));
    }

    #[test]
    fn a_connection_lost_on_the_character_screen_or_while_leaving_leads_to_the_login_screen() {
        for command in [NetCommand::Restart,NetCommand::Logout] {
            let mut network=playing();
            network.command(command).unwrap();
            assert_eq!(network.place(),None,"on the way out");
        }
        let mut network=playing();
        network.command(NetCommand::Restart).unwrap();
        network.receive_game(&encode(&[0x5f,1,0,0,0])).unwrap();
        assert_eq!(network.place(),None,"on the character screen");
    }

    #[test]
    fn whoever_may_not_leave_still_goes_back() {
        let mut network=playing();
        network.command(NetCommand::Restart).unwrap();
        network.receive_game(&encode(&[0x5f,0,0,0,0])).unwrap();
        assert_eq!(network.place(),Some(PLACE()));
        network.command(NetCommand::Logout).unwrap();
        network.receive_game(&encode(&[0x25])).unwrap();
        assert_eq!(network.place(),Some(PLACE()));
    }

    #[test]
    fn a_password_the_server_has_not_judged_is_known() {
        let mut network=Network::default();
        network.start_return("tilda".into(),"secret",&PLACE()).unwrap();
        assert!(!network.unjudged(),"nothing sent yet");
        let mut network=asking();
        assert!(network.unjudged());
        assert!(answer(&mut network,&[1,3]).is_err());
        assert!(!network.unjudged());
        let mut network=asking();
        let_in(&mut network,true);
        assert!(!network.unjudged());
    }

    #[test]
    fn an_account_in_use_is_told_from_a_wrong_password() {
        for (code,in_use) in [(7,true),(3,false)] {
            let mut network=asking();
            assert!(answer(&mut network,&[1,code]).is_err());
            network.disconnect();
            assert_eq!(network.take_refused().unwrap().in_use(),in_use);
        }
    }

    /// `disconnected()` in `worker.js`: first `disconnect`, then `lobby_error`, which calls `forget_refused`.
    fn saved_after(mut network: Network) -> String {
        let mut saved=String::from("account=tilda\npassword=secret\n");
        network.disconnect();
        network.forget_refused(||saved.clear());
        saved
    }

    #[test]
    fn a_refusal_clears_the_saved_login_and_a_lost_connection_keeps_it() {
        let mut refused=asking();
        assert!(answer(&mut refused,&[1,3]).is_err());
        assert_eq!(saved_after(refused),"");
        let mut blocked=asking();
        assert!(answer(&mut blocked,&[2,0x20,0,0,0]).is_err());
        assert_eq!(saved_after(blocked),"");
        assert_eq!(saved_after(asking()),"account=tilda\npassword=secret\n");
        assert_eq!(saved_after(playing()),"account=tilda\npassword=secret\n");
    }
}
