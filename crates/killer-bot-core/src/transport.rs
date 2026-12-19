use killer_world::{NetCommand, NetEvent, NetHandle, PacketRecord, spawn_tapped_for};
use std::collections::VecDeque;

pub trait Transport {
    fn send(&mut self, command: NetCommand);
    fn poll(&mut self) -> Vec<NetEvent>;
    fn packets(&mut self) -> Vec<PacketRecord> {
        Vec::new()
    }
}

pub struct NetTransport {
    handle: NetHandle,
}

impl NetTransport {
    pub fn connect(host: String, port: u16, account: String, password: String) -> Self {
        Self::connect_for(l2_dat::Chronicle::C4, host, port, account, password)
    }

    pub fn connect_for(
        chronicle: l2_dat::Chronicle,
        host: String,
        port: u16,
        account: String,
        password: String,
    ) -> Self {
        Self { handle: spawn_tapped_for(chronicle, host, port, account, password) }
    }
}

impl Transport for NetTransport {
    fn send(&mut self, command: NetCommand) {
        let _ = self.handle.commands.send(command);
    }

    fn poll(&mut self) -> Vec<NetEvent> {
        self.handle.events.try_iter().collect()
    }

    fn packets(&mut self) -> Vec<PacketRecord> {
        self.handle.packets.as_ref().map(|packets| packets.try_iter().collect()).unwrap_or_default()
    }
}

#[derive(Default)]
pub struct FakeTransport {
    pub sent: Vec<NetCommand>,
    inbox: VecDeque<NetEvent>,
    tapped: Vec<PacketRecord>,
}

impl FakeTransport {
    pub fn push(&mut self, event: NetEvent) {
        self.inbox.push_back(event);
    }

    pub fn push_packet(&mut self, outgoing: bool, body: &[u8]) {
        self.tapped.push(PacketRecord { outgoing, body: body.to_vec() });
    }
}

impl Transport for FakeTransport {
    fn send(&mut self, command: NetCommand) {
        self.sent.push(command);
    }

    fn poll(&mut self) -> Vec<NetEvent> {
        self.inbox.drain(..).collect()
    }

    fn packets(&mut self) -> Vec<PacketRecord> {
        std::mem::take(&mut self.tapped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_transport_replays_pushed_events_once_and_records_sent_commands() {
        let mut transport = FakeTransport::default();
        transport.push(NetEvent::Connecting);
        assert_eq!(transport.poll().len(), 1);
        assert!(transport.poll().is_empty());
        transport.send(NetCommand::Appearing);
        assert_eq!(transport.sent, vec![NetCommand::Appearing]);
    }

    #[test]
    fn interlude_profile_parses_and_rejects_unknown_chronicle() {
        let ok = crate::profile::Profile::parse("account = \"bot\"\n[server]\nhost = \"192.168.2.186\"\nport = 2106\nchronicle = \"interlude\"\n").unwrap();
        assert_eq!(ok.server.parsed_chronicle(), l2_dat::Chronicle::Interlude);
        let bad = crate::profile::Profile::parse("account = \"bot\"\n[server]\nhost = \"192.168.2.186\"\nport = 2106\nchronicle = \"bogus\"\n");
        assert!(bad.is_err());
    }

    #[test]
    #[ignore]
    fn live_interlude_bot_transport_handshake() {
        let host = std::env::var("L2_HOST").unwrap_or_else(|_| "192.168.2.186".to_owned());
        let account = std::env::var("L2_ACCOUNT").unwrap_or_else(|_| "killerbottest".to_owned());
        let password = std::env::var("L2_PASSWORD").unwrap_or_else(|_| "killerbottest".to_owned());
        let mut transport = NetTransport::connect_for(l2_dat::Chronicle::Interlude, host, 2106, account, password);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut saw_servers = false;
        let mut saw_chars = false;
        while std::time::Instant::now() < deadline {
            for event in transport.poll() {
                match event {
                    NetEvent::ServerList(servers) => {
                        assert!(!servers.is_empty(), "empty server list");
                        saw_servers = true;
                        transport.send(NetCommand::ChooseServer(servers[0].id));
                    }
                    NetEvent::Session(_) => {
                        saw_chars = true;
                        break;
                    }
                    NetEvent::Error(err) => panic!("net error: {err}"),
                    _ => {}
                }
            }
            if saw_chars {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(saw_servers, "did not receive ServerList from Interlude login server");
        assert!(saw_chars, "did not receive CharSelect from Interlude game server");
    }
}
