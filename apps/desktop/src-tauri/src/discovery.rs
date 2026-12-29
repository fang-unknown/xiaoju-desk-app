#[cfg(all(not(test), any(target_os = "macos", target_os = "linux")))]
use std::process::Stdio;
#[cfg(all(not(test), any(target_os = "macos", target_os = "linux")))]
use tokio::process::Command;

#[cfg(any(target_os = "macos", target_os = "linux", test))]
pub const MDNS_SERVICE_TYPE: &str = "_xiaoju-desk._tcp";

#[cfg(any(target_os = "macos", test))]
pub fn build_mdns_register_args(instance_name: &str, port: u16) -> Vec<String> {
    vec![
        "-R".into(),
        instance_name.into(),
        MDNS_SERVICE_TYPE.into(),
        "local".into(),
        port.to_string(),
        "version=0.1.0".into(),
    ]
}

#[cfg(target_os = "linux")]
pub fn build_avahi_register_args(instance_name: &str, port: u16) -> Vec<String> {
    vec![
        instance_name.into(),
        MDNS_SERVICE_TYPE.into(),
        port.to_string(),
        "version=0.1.0".into(),
    ]
}

/// Build a minimal unsolicited mDNS response packet advertising `_xiaoju-desk._tcp.local`
/// (PTR + SRV + TXT + A) so Android `NsdManager` and iOS `NWBrowser` can discover the Windows hub
/// without needing Apple Bonjour installed.
#[cfg(any(target_os = "windows", test))]
pub fn build_mdns_announce_packet(instance: &str, host_label: &str, ip: [u8; 4], port: u16) -> Vec<u8> {
    fn push_name(buf: &mut Vec<u8>, labels: &[&str]) {
        for lbl in labels {
            let b = lbl.as_bytes();
            let len = b.len().min(63);
            buf.push(len as u8);
            buf.extend_from_slice(&b[..len]);
        }
        buf.push(0);
    }
    fn push_rr_header(buf: &mut Vec<u8>, rtype: u16, class: u16, ttl: u32, rdata: &[u8]) {
        buf.extend_from_slice(&rtype.to_be_bytes());
        buf.extend_from_slice(&class.to_be_bytes());
        buf.extend_from_slice(&ttl.to_be_bytes());
        buf.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        buf.extend_from_slice(rdata);
    }

    let mut pkt = Vec::with_capacity(256);
    // DNS Header: ID=0, Flags=0x8400 (QR=1, AA=1), QD=0, AN=4, NS=0, AR=0
    pkt.extend_from_slice(&[0x00, 0x00, 0x84, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00]);

    // 1. PTR: _xiaoju-desk._tcp.local -> <instance>._xiaoju-desk._tcp.local
    push_name(&mut pkt, &["_xiaoju-desk", "_tcp", "local"]);
    let mut ptr_rdata = Vec::new();
    push_name(&mut ptr_rdata, &[instance, "_xiaoju-desk", "_tcp", "local"]);
    push_rr_header(&mut pkt, 12, 0x0001, 120, &ptr_rdata);

    // 2. SRV: <instance>._xiaoju-desk._tcp.local -> <host>.local:port
    push_name(&mut pkt, &[instance, "_xiaoju-desk", "_tcp", "local"]);
    let mut srv_rdata = Vec::new();
    srv_rdata.extend_from_slice(&0u16.to_be_bytes()); // priority
    srv_rdata.extend_from_slice(&0u16.to_be_bytes()); // weight
    srv_rdata.extend_from_slice(&port.to_be_bytes());
    push_name(&mut srv_rdata, &[host_label, "local"]);
    push_rr_header(&mut pkt, 33, 0x8001, 120, &srv_rdata);

    // 3. TXT: version=0.1.0
    push_name(&mut pkt, &[instance, "_xiaoju-desk", "_tcp", "local"]);
    let txt_str = b"version=0.1.0";
    let mut txt_rdata = vec![txt_str.len() as u8];
    txt_rdata.extend_from_slice(txt_str);
    push_rr_header(&mut pkt, 16, 0x8001, 120, &txt_rdata);

    // 4. A: <host>.local -> IPv4
    push_name(&mut pkt, &[host_label, "local"]);
    push_rr_header(&mut pkt, 1, 0x8001, 120, &ip);

    pkt
}

/// Advertises the desktop hub on LAN via native mDNS (`dns-sd` on macOS,
/// `avahi-publish-service` on Linux, built-in UDP multicast mDNS announcer on Windows)
/// so mobile shells can auto-pair without scanning a QR code.
#[cfg(not(test))]
pub fn spawn_mdns_advertiser(port: u16) {
    #[cfg(target_os = "macos")]
    {
        let args = build_mdns_register_args("XiaoJu Desk", port);
        tokio::spawn(async move {
            let mut cmd = Command::new("/usr/bin/dns-sd");
            cmd.args(&args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            if let Ok(mut child) = cmd.spawn() {
                let pid = child.id().unwrap_or(0);
                crate::lifecycle::register_child_pid(pid);
                let _ = child.wait().await;
                crate::lifecycle::unregister_child_pid(pid);
            }
        });
    }
    #[cfg(target_os = "linux")]
    {
        let args = build_avahi_register_args("XiaoJu Desk", port);
        tokio::spawn(async move {
            let mut cmd = Command::new("avahi-publish-service");
            cmd.args(&args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            if let Ok(mut child) = cmd.spawn() {
                let pid = child.id().unwrap_or(0);
                crate::lifecycle::register_child_pid(pid);
                let _ = child.wait().await;
                crate::lifecycle::unregister_child_pid(pid);
            }
        });
    }
    #[cfg(target_os = "windows")]
    {
        tokio::spawn(async move {
            let host = std::env::var("COMPUTERNAME")
                .unwrap_or_else(|_| "xiaoju-win".into())
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>();
            let host_label = if host.is_empty() { "xiaoju-win".to_string() } else { host };
            let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") else {
                return;
            };
            let _ = sock.set_multicast_ttl_v4(255);
            let target = "224.0.0.251:5353";
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(4));
            let mut cached_ip: Option<[u8; 4]> = None;
            let mut pkt: Vec<u8> = Vec::new();
            let mut tick: u64 = 0;
            loop {
                interval.tick().await;
                if cached_ip.is_none() || tick % 8 == 0 {
                    if let Ok(std::net::IpAddr::V4(v4)) = local_ip_address::local_ip() {
                        let oct = v4.octets();
                        if cached_ip != Some(oct) {
                            cached_ip = Some(oct);
                            pkt = build_mdns_announce_packet("XiaoJu Desk", &host_label, oct, port);
                        }
                    }
                }
                tick = tick.wrapping_add(1);
                if !pkt.is_empty() {
                    let _ = sock.send_to(&pkt, target);
                }
            }
        });
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = port;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mdns_service_args() {
        let args = build_mdns_register_args("XiaoJu Desk", 8088);
        assert_eq!(args[0], "-R");
        assert_eq!(args[1], "XiaoJu Desk");
        assert_eq!(args[2], "_xiaoju-desk._tcp");
        assert_eq!(args[3], "local");
        assert_eq!(args[4], "8088");
    }

    #[test]
    fn test_mdns_announce_packet_structure() {
        let pkt = build_mdns_announce_packet("XiaoJu Desk", "xiaoju-win", [192, 168, 2, 110], 8089);
        assert_eq!(&pkt[0..4], &[0x00, 0x00, 0x84, 0x00]); // QR=1, AA=1
        assert_eq!(&pkt[6..8], &[0x00, 0x04]); // 4 answers (PTR, SRV, TXT, A)
        assert_eq!(&pkt[pkt.len() - 4..], &[192, 168, 2, 110]); // ends with IPv4
    }
}
