use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64,Ordering};
use std::time::Instant;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{Message, handshake::server::{Request, Response, ErrorResponse}, protocol::WebSocketConfig};

#[derive(Parser)]
struct Args {
    #[arg(long, default_value="127.0.0.1:8081")]
    bind: String,
    #[arg(long, env="KILLER_LOGIN_TARGET")]
    login: String,
    #[arg(long, env="KILLER_GAME_TARGET")]
    game: String,
    /// Login server port that expects a PROXY protocol v2 header with the player's address.
    /// When set, a login without a trusted player address, or while this port can't be reached, is refused.
    #[arg(long, env="KILLER_LOGIN_PROXY_TARGET", requires="trusted_proxy")]
    login_proxy: Option<String>,
    /// Game server port that expects the same header, so that IP bans and limits there apply to one player.
    /// When set, players are refused under the same conditions.
    #[arg(long, env="KILLER_GAME_PROXY_TARGET", requires="trusted_proxy")]
    game_proxy: Option<String>,
    /// Host names or addresses, separated by commas, whose X-Forwarded-For header is believed.
    #[arg(long, env="KILLER_TRUSTED_PROXY")]
    trusted_proxy: Option<String>,
    /// For a rollback to servers without the PROXY ports: instead of refusing, use the normal targets
    /// under this gateway's own address. IP bans then don't work and all players share one set of limits.
    #[arg(long, env="KILLER_ALLOW_MISSING_ADDRESS", value_parser=clap::builder::BoolishValueParser::new())]
    allow_missing_address: bool,
    #[arg(long, default_value="http://127.0.0.1:8080")]
    origin: String,
    #[arg(long, default_value_t=32)]
    max_connections: usize,
}

struct Trace {
    buffer: Vec<u8>,
    seen: VecDeque<String>,
}

impl Trace {
    fn new() -> Trace {
        Trace {buffer: Vec::new(), seen: VecDeque::new()}
    }

    fn feed(&mut self,arrow: &str,at: f32,bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
        while self.buffer.len()>=3 {
            let length=usize::from(u16::from_le_bytes([self.buffer[0],self.buffer[1]]));
            if length<3 || self.buffer.len()<length {break;}
            let opcode=self.buffer[2];
            self.buffer.drain(..length);
            if self.seen.len()==24 {self.seen.pop_front();}
            self.seen.push_back(format!("{at:.2}s {arrow} 0x{opcode:02x} ({length}b)"));
        }
    }
}

fn reject() -> ErrorResponse {
    let mut response=ErrorResponse::new(Some("origem ou rota recusada".into()));
    *response.status_mut()=tokio_tungstenite::tungstenite::http::StatusCode::FORBIDDEN;
    response
}

/// The address our own reverse proxy saw. Earlier entries come from the client and can be forged.
fn forwarded_address(request: &Request) -> Option<IpAddr> {
    let last=request.headers().get_all("x-forwarded-for").iter().next_back()?;
    // Split the bytes first: the client's part may not be text at all.
    let address=last.as_bytes().rsplit(|&byte|byte==b',').next()?;
    std::str::from_utf8(address).ok()?.trim().parse::<IpAddr>().ok().map(|address|address.to_canonical())
}

/// Names are resolved on every connection, because a container gets a new address when it is recreated.
async fn check_trusted_proxy(peer: IpAddr,trusted: &str) -> Result<(),String> {
    let mut failed=String::new();
    for name in trusted.split(',').map(str::trim).filter(|name|!name.is_empty()) {
        match tokio::net::lookup_host((name,0)).await {
            Ok(mut addresses)=>if addresses.any(|address|address.ip().to_canonical()==peer.to_canonical()) {return Ok(());},
            Err(error)=>failed.push_str(&format!("; {name} não foi resolvido ({error})")),
        }
    }
    Err(format!("{peer} não é um proxy confiável{failed}"))
}

/// PROXY protocol v2 header for a TCP connection from `player`. The rest of the fields are unknown here and unused.
fn proxy_header(player: IpAddr) -> Vec<u8> {
    let mut header=b"\r\n\r\n\0\r\nQUIT\n\x21".to_vec();
    match player {
        IpAddr::V4(address)=>{header.extend([0x11,0,12]);header.extend(address.octets());header.extend([0;8]);}
        IpAddr::V6(address)=>{header.extend([0x21,0,36]);header.extend(address.octets());header.extend([0;20]);}
    }
    header
}

/// Connects to the port that takes the player's address, or says why that can't be done.
async fn connect_with_address(proxied: &str,trusted: &str,peer: IpAddr,forwarded: Option<IpAddr>) -> Result<TcpStream,String> {
    let player=forwarded.ok_or("sem endereço do jogador no X-Forwarded-For")?;
    let limit=Duration::from_secs(2);
    timeout(limit,check_trusted_proxy(peer,trusted)).await.map_err(|_|format!("a consulta de {trusted} não respondeu"))??;
    let mut tcp=timeout(limit,TcpStream::connect(proxied)).await
        .map_err(|_|format!("{proxied} não respondeu"))?
        .map_err(|error|format!("{proxied} indisponível ({error})"))?;
    tcp.write_all(&proxy_header(player)).await.map_err(|error|format!("{proxied} fechou a conexão ({error})"))?;
    Ok(tcp)
}

/// Connects a player with their address on routes that have a PROXY port. Without the address the servers would
/// treat all players as one, so the connection is refused unless `--allow-missing-address` is on.
async fn connect_server(args: &Args,route: &str,peer: IpAddr,forwarded: Option<IpAddr>) -> io::Result<TcpStream> {
    let (target,proxied)=if route=="/login" {(&args.login,&args.login_proxy)} else {(&args.game,&args.game_proxy)};
    if let (Some(proxied),Some(trusted))=(proxied,&args.trusted_proxy) {
        match connect_with_address(proxied,trusted,peer,forwarded).await {
            Ok(tcp)=>return Ok(tcp),
            Err(reason) if args.allow_missing_address=>eprintln!("[{route}] {reason}: conexão sem o endereço do jogador"),
            Err(reason)=>return Err(io::Error::other(format!("[{route}] recusada, {reason}"))),
        }
    }
    TcpStream::connect(target).await
}

async fn relay(socket: TcpStream,args: &Args) -> Result<(),Box<dyn std::error::Error + Send + Sync>> {
    let peer=socket.peer_addr()?.ip();
    let mut forwarded=None;
    let mut route_name=None;
    #[allow(clippy::result_large_err)]
    let callback=|request:&Request,response:Response| {
        if !request.headers().get("origin").and_then(|value|value.to_str().ok()).is_some_and(|origin|args.origin.split(',').any(|allowed|allowed.trim()==origin)) {
            return Err(reject());
        }
        if !matches!(request.uri().path(),"/login" | "/game") {return Err(reject());}
        forwarded=forwarded_address(request);
        route_name=Some(request.uri().path().to_string());
        if request.uri().query().is_some() {return Err(reject());}
        Ok(response)
    };
    let config=WebSocketConfig::default().max_message_size(Some(65536)).max_frame_size(Some(65536));
    let websocket=timeout(Duration::from_secs(10),tokio_tungstenite::accept_hdr_async_with_config(socket,callback,Some(config))).await??;
    let target_route=route_name.ok_or_else(||io::Error::from(io::ErrorKind::InvalidInput))?;
    let tcp=timeout(Duration::from_secs(10),connect_server(args,&target_route,peer,forwarded)).await??;
    tcp.set_nodelay(true)?;
    let (mut ws_out,mut ws_in)=websocket.split();
    let (mut tcp_in,mut tcp_out)=tcp.into_split();
    let route=target_route.clone();
    let started=Instant::now();
    let sent=Arc::new(AtomicU64::new(0));
    let received=Arc::new(AtomicU64::new(0));
    let (sent_up,received_down)=(sent.clone(),received.clone());
    let up_trace=Arc::new(Mutex::new((Trace::new(),Trace::new())));
    let down_trace=up_trace.clone();
    let trace_view=up_trace.clone();
    let upstream=async move {
        let reason=loop {
            match ws_in.next().await {
                None=>break "navegador fechou o transporte sem Close".to_string(),
                Some(Err(error))=>break format!("erro do WebSocket do navegador: {error}"),
                Some(Ok(Message::Binary(bytes)))=>{
                    sent_up.fetch_add(bytes.len() as u64,Ordering::Relaxed);
                    if let Ok(mut trace)=up_trace.lock() {trace.0.feed("C->S",started.elapsed().as_secs_f32(),&bytes);}
                    if let Err(error)=tcp_out.write_all(&bytes).await {break format!("erro ao escrever no servidor: {error}");}
                }
                Some(Ok(Message::Close(frame)))=>break format!("navegador enviou Close {frame:?}"),
                Some(Ok(Message::Ping(_) | Message::Pong(_)))=>{}
                Some(Ok(_))=>break "navegador enviou frame que não é binário".to_string(),
            }
        };
        let _=tcp_out.shutdown().await;
        reason
    };
    let downstream=async move {
        let mut bytes=vec![0;32768];
        loop {
            match tcp_in.read(&mut bytes).await {
                Ok(0)=>{let _=ws_out.close().await;break "servidor L2 fechou a conexão (EOF)".to_string();}
                Ok(count)=>{
                    received_down.fetch_add(count as u64,Ordering::Relaxed);
                    if let Ok(mut trace)=down_trace.lock() {trace.1.feed("S->C",started.elapsed().as_secs_f32(),&bytes[..count]);}
                    if let Err(error)=ws_out.send(Message::Binary(bytes[..count].to_vec().into())).await {break format!("erro ao enviar ao navegador: {error}");}
                }
                Err(error)=>break format!("erro de leitura do servidor L2: {error}"),
            }
        }
    };
    let reason=tokio::select! {reason=upstream=>reason,reason=downstream=>reason};
    eprintln!("[{route}] encerrada após {:.1}s, navegador→servidor {} bytes, servidor→navegador {} bytes: {reason}",started.elapsed().as_secs_f32(),sent.load(Ordering::Relaxed),received.load(Ordering::Relaxed));
    if route=="/game"
        && let Ok(trace)=trace_view.lock()
    {
        let mut lines: Vec<(f32,&String)>=trace.0.seen.iter().chain(trace.1.seen.iter()).map(|line|(line.split('s').next().and_then(|time|time.parse::<f32>().ok()).unwrap_or(0.0),line)).collect();
        lines.sort_by(|a,b|a.0.total_cmp(&b.0));
        for (_,line) in lines {eprintln!("  {line}");}
    }
    Ok(())
}

#[tokio::main(flavor="current_thread")]
async fn main() -> Result<(),Box<dyn std::error::Error>> {
    let args=Arc::new(Args::parse());
    if args.max_connections==0 {return Err("--max-connections deve ser positivo".into());}
    let listener=TcpListener::bind(&args.bind).await?;
    let limit=Arc::new(Semaphore::new(args.max_connections));
    println!("Gateway em {}",listener.local_addr()?);
    if args.allow_missing_address {eprintln!("ATENÇÃO: --allow-missing-address está ligado, jogadores podem entrar sem o próprio endereço");}
    loop {
        let (socket,_)=listener.accept().await?;
        let Ok(permit)=limit.clone().try_acquire_owned() else {drop(socket);continue;};
        let args=args.clone();
        tokio::spawn(async move {
            let _permit=permit;
            if let Err(error)=relay(socket,&args).await {eprintln!("conexão encerrada ou recusada: {error}");}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    #[tokio::test]
    async fn relay_preserves_bytes_and_propagates_backend_close() {
        let tcp=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let destination=tcp.local_addr().unwrap().to_string();
        let echo=tokio::spawn(async move {
            let (mut stream,_)=tcp.accept().await.unwrap();
            let mut bytes=[0;9];
            stream.read_exact(&mut bytes).await.unwrap();
            assert_eq!(bytes,[5,0,1,2,3,4,0,8,9]);
            stream.write_all(&bytes[..1]).await.unwrap();
            stream.write_all(&bytes[1..]).await.unwrap();
            stream.shutdown().await.unwrap();
        });
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address=listener.local_addr().unwrap();
        let server=tokio::spawn(async move {
            let args=Args {bind:String::new(),login:destination.clone(),game:destination,origin:"http://localhost:8080".into(),max_connections:1,login_proxy:None,game_proxy:None,trusted_proxy:None,allow_missing_address:false};
            let (stream,_)=listener.accept().await.unwrap();
            relay(stream,&args).await.unwrap();
        });
        let mut request=format!("ws://{address}/login").into_client_request().unwrap();
        request.headers_mut().insert("origin","http://localhost:8080".parse().unwrap());
        let (mut socket,_)=tokio_tungstenite::connect_async(request).await.unwrap();
        socket.send(Message::Binary(vec![5,0,1].into())).await.unwrap();
        socket.send(Message::Binary(vec![2,3,4,0,8,9].into())).await.unwrap();
        let result=timeout(Duration::from_secs(3),async {
            let mut bytes=Vec::new();
            while let Some(message)=socket.next().await {
                match message.unwrap() {Message::Binary(part)=>bytes.extend(part),Message::Close(_)=>break,_=>{}}
            }
            bytes
        }).await.unwrap();
        assert_eq!(result,[5,0,1,2,3,4,0,8,9]);
        echo.await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn relay_accepts_any_origin_of_the_comma_separated_list_and_nothing_else() {
        let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let destination=listener.local_addr().unwrap().to_string();
        let allowed="https://play.example.com, http://localhost:8080";
        for (origin,accepted) in [("https://play.example.com",true),("http://localhost:8080",true),("https://play.example.com.evil.invalid",false),("http://evil.invalid",false)] {
            let gateway=TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address=gateway.local_addr().unwrap();
            let args=Args {bind:String::new(),login:destination.clone(),game:destination.clone(),origin:allowed.into(),max_connections:1,login_proxy:None,game_proxy:None,trusted_proxy:None,allow_missing_address:false};
            let server=tokio::spawn(async move {let (stream,_)=gateway.accept().await.unwrap();relay(stream,&args).await.is_ok()});
            let mut request=format!("ws://{address}/login").into_client_request().unwrap();
            request.headers_mut().insert("origin",origin.parse().unwrap());
            let connected=tokio_tungstenite::connect_async(request).await.is_ok();
            assert_eq!(connected,accepted,"{origin}");
            if accepted {let (_peer,_)=listener.accept().await.unwrap();}
            server.abort();
        }
    }

    #[tokio::test]
    async fn relay_rejects_other_origins_and_unconfigured_routes_before_tcp() {
        for (origin,path) in [("http://evil.invalid","/login"),("http://localhost:8080","/other"),("http://localhost:8080","/game?host=other")] {
            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address=listener.local_addr().unwrap();
            let server=tokio::spawn(async move {
                let (stream,_)=listener.accept().await.unwrap();
                relay(stream,&Args {bind:String::new(),login:"127.0.0.1:1".into(),game:"127.0.0.1:1".into(),origin:"http://localhost:8080".into(),max_connections:1,login_proxy:None,game_proxy:None,trusted_proxy:None,allow_missing_address:false}).await.is_err()
            });
            let mut request=format!("ws://{address}{path}").into_client_request().unwrap();
            request.headers_mut().insert("origin",origin.parse().unwrap());
            let result=tokio_tungstenite::connect_async(request).await;
            assert!(matches!(result,Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status()==403));
            assert!(server.await.unwrap());
        }
    }

    #[derive(Clone,Copy,Debug,PartialEq)]
    enum Port {Open,Closed,Silent}

    /// An address that never answers a connection attempt: an unassigned loopback address on macOS,
    /// elsewhere a port whose queue is full. Keep the sockets while it is in use.
    async fn silent_port() -> (String,Option<TcpListener>,Vec<TcpStream>) {
        let wait=Duration::from_millis(300);
        if timeout(wait,TcpStream::connect("127.0.0.2:9")).await.is_err() {return ("127.0.0.2:9".into(),None,Vec::new());}
        let socket=tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener=socket.listen(1).unwrap();
        let address=listener.local_addr().unwrap();
        let mut queued=Vec::new();
        while let Ok(stream)=timeout(wait,TcpStream::connect(address)).await {
            queued.push(stream.unwrap());
            assert!(queued.len()<64,"the queue never fills");
        }
        (address.to_string(),Some(listener),queued)
    }

    #[derive(Debug,Default,PartialEq)]
    struct Outcome {plain: Option<Vec<u8>>,proxied: Option<Vec<u8>>,refusal: Option<String>}

    /// Connects through a gateway and returns the first bytes the route's normal and proxy ports received,
    /// or why the gateway refused. The other route's ports are closed, so using the wrong server fails the test.
    async fn first_bytes(port: Port,trusted: &str,forwarded: &[&str],path: &str,allow_missing_address: bool) -> Outcome {
        async fn accept(listener: Option<TcpListener>,expected: usize) -> Option<Vec<u8>> {
            let (mut stream,_)=listener?.accept().await.unwrap();
            let mut bytes=vec![0;expected];
            stream.read_exact(&mut bytes).await.unwrap();
            Some(bytes)
        }
        let plain=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxied=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let silent=if port==Port::Silent {Some(silent_port().await)} else {None};
        let proxy_address=silent.as_ref().map_or_else(||proxied.local_addr().unwrap().to_string(),|silent|silent.0.clone());
        let own=[plain.local_addr().unwrap().to_string(),proxy_address];
        let closed=["127.0.0.1:1".to_string(),"127.0.0.1:1".to_string()];
        let ([login,login_proxy],[game,game_proxy])=if path=="/login" {(own,closed)} else {(closed,own)};
        let args=Args {
            bind:String::new(),login,game,origin:"http://localhost:8080".into(),max_connections:1,
            login_proxy:Some(login_proxy),game_proxy:Some(game_proxy),trusted_proxy:Some(trusted.into()),allow_missing_address,
        };
        let proxied=(port==Port::Open).then_some(proxied);
        let gateway=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut request=format!("ws://{}{path}",gateway.local_addr().unwrap()).into_client_request().unwrap();
        request.headers_mut().insert("origin","http://localhost:8080".parse().unwrap());
        for value in forwarded {request.headers_mut().append("x-forwarded-for",value.as_bytes().try_into().unwrap());}
        let mut server=tokio::spawn(async move {let (stream,_)=gateway.accept().await.unwrap();relay(stream,&args).await.map_err(|error|error.to_string())});
        let (mut socket,_)=tokio_tungstenite::connect_async(request).await.unwrap();
        // A refused connection may already be closed.
        let _=socket.send(Message::Binary(vec![1,2,3].into())).await;
        let v6=forwarded.last().is_some_and(|value|value.rsplit(',').next().unwrap().contains(':') && !value.contains("::ffff:"));
        let has_proxy=proxied.is_some();
        let outcome=timeout(Duration::from_secs(8),async {
            tokio::select! {
                bytes=accept(Some(plain),3)=>Outcome {plain:bytes,..Default::default()},
                bytes=accept(proxied,if v6 {55} else {31}),if has_proxy=>Outcome {proxied:bytes,..Default::default()},
                result=&mut server=>Outcome {refusal:result.unwrap().err(),..Default::default()},
            }
        }).await.unwrap();
        server.abort();
        outcome
    }

    #[tokio::test]
    async fn both_routes_carry_the_address_the_trusted_proxy_saw() {
        for path in ["/login","/game"] {for (forwarded,address) in [
            (vec!["203.0.113.7"],vec![0x11,0,12,203,0,113,7]),
            (vec!["::ffff:203.0.113.7"],vec![0x11,0,12,203,0,113,7]),
            // A player can send this header too. Only what the proxy added last counts.
            (vec!["198.51.100.1, 203.0.113.7"],vec![0x11,0,12,203,0,113,7]),
            (vec!["\u{e9}, 203.0.113.7"],vec![0x11,0,12,203,0,113,7]),
            (vec!["198.51.100.1","203.0.113.7"],vec![0x11,0,12,203,0,113,7]),
            (vec!["2001:db8::7"],vec![0x21,0,36,0x20,1,0x0d,0xb8,0,0,0,0,0,0,0,0,0,0,0,7]),
        ] {
            let proxied=first_bytes(Port::Open,"other.invalid, localhost",&forwarded,path,false).await.proxied.unwrap();
            assert_eq!(&proxied[..13],b"\r\n\r\n\0\r\nQUIT\n\x21");
            assert_eq!(&proxied[13..13+address.len()],address);
            assert_eq!(&proxied[proxied.len()-3..],[1,2,3]);
        }}
    }

    #[tokio::test]
    async fn without_the_players_address_a_connection_is_refused_unless_the_switch_is_on() {
        let player=vec!["203.0.113.7"];
        for path in ["/login","/game"] {for (port,trusted,forwarded,reason) in [
            (Port::Open,"192.0.2.1",player.clone(),"127.0.0.1 não é um proxy confiável"),
            (Port::Open,"caddy.invalid",player.clone(),"caddy.invalid não foi resolvido"),
            (Port::Open,"127.0.0.1",vec![],"sem endereço do jogador"),
            (Port::Open,"127.0.0.1",vec!["203.0.113.7, unknown"],"sem endereço do jogador"),
            (Port::Closed,"127.0.0.1",player.clone(),"indisponível"),
            (Port::Silent,"127.0.0.1",player.clone(),"não respondeu"),
        ] {
            let case=format!("{port:?} {trusted} {forwarded:?} {path}");
            let refused=first_bytes(port,trusted,&forwarded,path,false).await;
            assert_eq!((refused.plain,refused.proxied),(None,None),"{case}");
            let refusal=refused.refusal.unwrap();
            assert!(refusal.starts_with(&format!("[{path}] recusada, ")) && refusal.contains(reason),"{case}: {refusal}");
            let allowed=first_bytes(port,trusted,&forwarded,path,true).await;
            assert_eq!(allowed,Outcome {plain:Some(vec![1,2,3]),..Default::default()},"{case}");
        }}
    }

    #[test]
    fn the_switch_is_off_by_default() {
        let command=["gateway","--login=a:1","--game=a:2"];
        assert!(!Args::parse_from(command).allow_missing_address);
        assert!(Args::parse_from(command.into_iter().chain(["--allow-missing-address"])).allow_missing_address);
    }
}
