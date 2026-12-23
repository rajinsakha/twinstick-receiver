//! Prints a test vector and, with `send <host:port> <code>`, sends a short test sequence
//! (HELLO, then W down/up) like a phone would.
use twinstick_receiver::proto::*;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("send") {
        let to = args.get(1).expect("host:port");
        let code = args.get(2).expect("pairing code");
        let c = Crypto::new(&derive_key(code));
        let sock = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        sock.set_read_timeout(Some(std::time::Duration::from_millis(500))).unwrap();
        let session = rand::random::<u32>() & !REPLY_BIT;
        sock.send_to(&c.seal(T_HELLO, session, 1, b"test client"), to).unwrap();
        let mut buf = [0u8; 256];
        match sock.recv_from(&mut buf) {
            Ok((n, _)) => match c.open(&buf[..n]) {
                Some(p) if p.kind == T_WELCOME => println!("WELCOME caps={} name={}", p.payload[0], String::from_utf8_lossy(&p.payload[1..])),
                _ => println!("bad reply"),
            },
            Err(e) => println!("no reply: {e}"),
        }
        sock.send_to(&c.seal(T_KEYS, session, 2, &[0, 0, 0x1A, 0, 0, 0, 0, 0]), to).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        sock.send_to(&c.seal(T_KEYS, session, 3, &[0; 8]), to).unwrap();
        sock.send_to(&c.seal(T_MOUSE, session, 4, &[0, 10, 0, 5, 0, 0, 0]), to).unwrap();
        sock.send_to(&c.seal(T_BYE, session, 5, &[]), to).unwrap();
        return;
    }
    let key = derive_key("ABCD-EFGH-JKMN-PQRS");
    let c = Crypto::new(&key);
    let pkt = c.seal(T_HELLO, 0x01020304, 1, b"test");
    println!(
        "{{\n  \"code\": \"ABCD-EFGH-JKMN-PQRS\",\n  \"key\": \"{}\",\n  \"hello_session_01020304_counter_1_payload_test\": \"{}\"\n}}",
        hex(&key),
        hex(&pkt)
    );
}
