use std::process::Stdio;
use tokio::process::Command;

pub const MDNS_SERVICE_TYPE: &str = "_xiaoju-desk._tcp";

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

/// Advertises the desktop hub on LAN via native mDNS (`dns-sd` on macOS,
/// `avahi-publish-service` on Linux) so mobile shells can auto-pair without scanning a QR code.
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
            let _ = cmd.status().await;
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
            let _ = cmd.status().await;
        });
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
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
}
