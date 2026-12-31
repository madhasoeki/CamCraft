//! Core receiver pipeline for CamCraft desktop (Linux & Windows).
//!
//! Modules follow `docs/DESIGN.md` §3.1 (`net`, `adb`, `client`, `decoder`, `discovery`, `vcam`, `vmic`)
//! plus `updater` for in-app GitHub Release updates.

use thiserror::Error;

/// Core pipeline error type.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("protocol error: {0}")]
    Protocol(#[from] camcraft_protocol::ProtocolError),

    #[error("ADB error: {0}")]
    Adb(#[from] adb::AdbError),

    #[error("client network error: {0}")]
    Client(#[from] client::ClientError),

    #[error("video decoder error: {0}")]
    Decoder(#[from] decoder::DecoderError),

    #[error("mDNS discovery error: {0}")]
    Discovery(#[from] discovery::DiscoveryError),

    #[error("virtual camera error: {0}")]
    Vcam(#[from] vcam::VcamError),

    #[error("virtual microphone error: {0}")]
    Vmic(#[from] vmic::VmicError),

    #[error("updater error: {0}")]
    Update(#[from] updater::UpdateError),

    #[error("USB AOA transport error: {0}")]
    UsbAoa(#[from] usb_aoa::UsbAoaError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Platform-independent sink abstraction for decoded video frames (`docs/PRD.md` §6.3).
pub trait VideoOutputSink: Send {
    /// Writes one decoded raw video frame (e.g., YUV420p/YUYV) to the virtual camera device.
    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), CoreError>;
}

/// Platform-independent sink abstraction for decoded audio samples (`docs/PRD.md` §6.3).
pub trait AudioOutputSink: Send {
    /// Writes decoded S16LE PCM audio samples to the virtual microphone device.
    fn write_samples(
        &mut self,
        sample_rate: u32,
        channels: u16,
        pcm_s16le: &[u8],
    ) -> Result<(), CoreError>;
}

/// Asynchronous network client & CCFT demuxer (Stage 2+).
pub mod net {
    use std::collections::HashSet;
    use std::net::Ipv4Addr;

    use tracing::debug;

    /// An active, non-loopback local IPv4 network interface on this host.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct LocalIpv4Interface {
        pub name: String,
        pub ip: Ipv4Addr,
        pub netmask: Ipv4Addr,
        pub is_multicast: bool,
    }

    impl LocalIpv4Interface {
        /// Returns `true` if `target` falls within this interface's IPv4 subnet.
        #[must_use]
        pub fn contains_ip(&self, target: Ipv4Addr) -> bool {
            let mask = u32::from(self.netmask);
            mask != 0 && (u32::from(self.ip) & mask) == (u32::from(target) & mask)
        }

        /// Returns `true` for wireless interfaces (Linux `wl*` or Windows `Wi-Fi` / `WLAN` / `Wireless`).
        #[must_use]
        pub fn is_wireless(&self) -> bool {
            let lower = self.name.to_ascii_lowercase();
            lower.starts_with("wl")
                || lower.contains("wi-fi")
                || lower.contains("wlan")
                || lower.contains("wireless")
        }
    }

    /// Returns the default CamCraft TCP endpoint address for USB ADB forwarding.
    #[must_use]
    pub fn usb_loopback_addr() -> String {
        debug!("Resolving default USB loopback endpoint");
        format!("127.0.0.1:{}", camcraft_protocol::DEFAULT_PORT)
    }

    /// Enumerates active, non-loopback IPv4 interfaces on this host.
    #[cfg(unix)]
    #[must_use]
    pub fn list_active_ipv4_interfaces() -> Vec<LocalIpv4Interface> {
        let mut addrs_ptr: *mut libc::ifaddrs = std::ptr::null_mut();
        // SAFETY: `addrs_ptr` is a valid aligned stack slot passed to `getifaddrs(3)`, which
        // initializes it on success (`rc == 0`) with a linked list freed by `freeifaddrs(3)`.
        let rc = unsafe { libc::getifaddrs(&raw mut addrs_ptr) };
        if rc != 0 || addrs_ptr.is_null() {
            return Vec::new();
        }

        struct IfAddrsGuard(*mut libc::ifaddrs);
        impl Drop for IfAddrsGuard {
            fn drop(&mut self) {
                // SAFETY: `self.0` was allocated by a successful `libc::getifaddrs` call and is
                // freed exactly once here when the guard drops.
                unsafe {
                    libc::freeifaddrs(self.0);
                }
            }
        }
        let _guard = IfAddrsGuard(addrs_ptr);

        let mut result = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = addrs_ptr;
        while !cur.is_null() {
            // SAFETY: `cur` is a non-null node in the valid `ifaddrs` list owned by `_guard`.
            let ifa = unsafe { &*cur };
            let flags = ifa.ifa_flags as libc::c_int;
            let is_up = (flags & libc::IFF_UP) != 0;
            let is_loopback = (flags & libc::IFF_LOOPBACK) != 0;
            let is_multicast = (flags & libc::IFF_MULTICAST) != 0;

            if is_up && !is_loopback && !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
                // SAFETY: `ifa.ifa_addr` is non-null and points to a valid `sockaddr` header
                // within the `ifaddrs` list owned by `_guard`.
                let family = unsafe { (*ifa.ifa_addr).sa_family as libc::c_int };
                if family == libc::AF_INET {
                    // SAFETY: `sa_family == AF_INET` guarantees `ifa.ifa_addr` points to a
                    // `libc::sockaddr_in`; `read_unaligned` avoids alignment assumptions.
                    let sin = unsafe {
                        std::ptr::read_unaligned(ifa.ifa_addr.cast::<libc::sockaddr_in>())
                    };
                    let ip = Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes());
                    if !ip.is_loopback() && !ip.is_unspecified() {
                        // SAFETY: `ifa.ifa_name` was verified non-null and points to a
                        // NUL-terminated C string inside the `ifaddrs` node owned by `_guard`.
                        let name = unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }
                            .to_string_lossy()
                            .into_owned();
                        let netmask = if !ifa.ifa_netmask.is_null() {
                            // SAFETY: `ifa.ifa_netmask` is non-null and within the `ifaddrs` node
                            // owned by `_guard`, starting with a valid `sa_family` header.
                            let mask_family =
                                unsafe { (*ifa.ifa_netmask).sa_family as libc::c_int };
                            if mask_family == libc::AF_INET {
                                // SAFETY: `mask_family == AF_INET` guarantees `ifa.ifa_netmask`
                                // points to a `libc::sockaddr_in`; `read_unaligned` avoids alignment issues.
                                let mask_sin = unsafe {
                                    std::ptr::read_unaligned(
                                        ifa.ifa_netmask.cast::<libc::sockaddr_in>(),
                                    )
                                };
                                Ipv4Addr::from(mask_sin.sin_addr.s_addr.to_ne_bytes())
                            } else {
                                Ipv4Addr::UNSPECIFIED
                            }
                        } else {
                            Ipv4Addr::UNSPECIFIED
                        };

                        if seen.insert((name.clone(), ip)) {
                            result.push(LocalIpv4Interface {
                                name,
                                ip,
                                netmask,
                                is_multicast,
                            });
                        }
                    }
                }
            }
            cur = ifa.ifa_next;
        }

        result
    }

    /// Enumerates active, non-loopback IPv4 interfaces on Windows using `GetAdaptersAddresses`.
    #[cfg(target_os = "windows")]
    #[must_use]
    pub fn list_active_ipv4_interfaces() -> Vec<LocalIpv4Interface> {
        use std::ptr::null_mut;
        use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            GAA_FLAG_INCLUDE_PREFIX, GetAdaptersAddresses, IF_TYPE_SOFTWARE_LOOPBACK,
            IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_NO_MULTICAST,
        };
        use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
        use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

        let mut buf_len: u32 = 16 * 1024;
        let mut buf = vec![0u8; buf_len as usize];

        for _ in 0..3 {
            // SAFETY: `buf` has length `buf_len` and receives `IP_ADAPTER_ADDRESSES_LH` structs.
            let rc = unsafe {
                GetAdaptersAddresses(
                    u32::from(AF_INET),
                    GAA_FLAG_INCLUDE_PREFIX,
                    null_mut(),
                    buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
                    &raw mut buf_len,
                )
            };
            if rc == NO_ERROR {
                break;
            }
            if rc == ERROR_BUFFER_OVERFLOW {
                buf.resize(buf_len as usize, 0);
                continue;
            }
            return Vec::new();
        }

        let mut result = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();

        while !cur.is_null() {
            // SAFETY: `cur` points to a valid `IP_ADAPTER_ADDRESSES_LH` node inside `buf`.
            let adapter = unsafe { &*cur };
            // SAFETY: `Flags` union field is valid for `IP_ADAPTER_ADDRESSES_LH`.
            let flags = unsafe { adapter.Anonymous2.Flags };
            let is_up = adapter.OperStatus == IfOperStatusUp;
            let is_loopback = adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK;
            let is_multicast = (flags & IP_ADAPTER_NO_MULTICAST) == 0;

            if is_up && !is_loopback {
                let name = if !adapter.FriendlyName.is_null() {
                    let mut len = 0usize;
                    // SAFETY: `FriendlyName` is a NUL-terminated UTF-16 string inside `buf`.
                    while unsafe { *adapter.FriendlyName.add(len) } != 0 && len < 256 {
                        len += 1;
                    }
                    // SAFETY: Bounded NUL-terminated UTF-16 slice inside `buf`.
                    let slice = unsafe { std::slice::from_raw_parts(adapter.FriendlyName, len) };
                    String::from_utf16_lossy(slice)
                } else {
                    "Ethernet".to_owned()
                };

                let mut uni = adapter.FirstUnicastAddress;
                while !uni.is_null() {
                    // SAFETY: `uni` points to a valid `IP_ADAPTER_UNICAST_ADDRESS_LH` inside `buf`.
                    let u = unsafe { &*uni };
                    let sa_ptr = u.Address.lpSockaddr;
                    if !sa_ptr.is_null()
                        && (u.Address.iSockaddrLength as usize)
                            >= std::mem::size_of::<SOCKADDR_IN>()
                    {
                        // SAFETY: `sa_ptr` points to at least `size_of::<SOCKADDR_IN>()` bytes.
                        let family = unsafe { (*sa_ptr).sa_family };
                        if family == AF_INET {
                            // SAFETY: `sa_family == AF_INET` guarantees `SOCKADDR_IN` layout.
                            let sin =
                                unsafe { std::ptr::read_unaligned(sa_ptr.cast::<SOCKADDR_IN>()) };
                            // SAFETY: `S_addr` is valid in `sin_addr.S_un`.
                            let ip_raw = unsafe { sin.sin_addr.S_un.S_addr };
                            let ip = Ipv4Addr::from(ip_raw.to_ne_bytes());
                            if !ip.is_loopback() && !ip.is_unspecified() {
                                let prefix = u.OnLinkPrefixLength.min(32);
                                let mask_u32 = if prefix == 0 {
                                    0
                                } else {
                                    u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)
                                };
                                let netmask = Ipv4Addr::from(mask_u32);
                                if seen.insert((name.clone(), ip)) {
                                    result.push(LocalIpv4Interface {
                                        name: name.clone(),
                                        ip,
                                        netmask,
                                        is_multicast,
                                    });
                                }
                            }
                        }
                    }
                    uni = u.Next;
                }
            }
            cur = adapter.Next;
        }

        result
    }

    /// Enumerates active, non-loopback IPv4 interfaces on this host.
    #[cfg(all(not(unix), not(target_os = "windows")))]
    #[must_use]
    pub fn list_active_ipv4_interfaces() -> Vec<LocalIpv4Interface> {
        Vec::new()
    }

    /// Returns interfaces whose subnet contains `target`, deduplicated by name and sorted
    /// with wireless interfaces (`wl*`) prioritized before wired interfaces.
    #[must_use]
    pub fn matching_interfaces_for_target(
        ifaces: &[LocalIpv4Interface],
        target: Ipv4Addr,
    ) -> Vec<LocalIpv4Interface> {
        if target.is_loopback() || target.is_unspecified() {
            return Vec::new();
        }

        let mut matched = Vec::new();
        let mut seen_names = HashSet::new();
        for iface in ifaces {
            if iface.contains_ip(target) && seen_names.insert(iface.name.clone()) {
                matched.push(iface.clone());
            }
        }

        matched.sort_by(|a, b| {
            b.is_wireless()
                .cmp(&a.is_wireless())
                .then_with(|| a.name.cmp(&b.name))
        });
        matched
    }
}

/// ADB tunnel helper (`adb forward`) (Stage 2+).
pub mod adb;

/// Asynchronous network client & CCFT demuxer (Stage 2+).
pub mod client;

/// Bounded video/audio frame queues and H.264/Opus decoders (Stage 4 / Stage 7).
pub mod decoder;
mod decoder_recovery;
mod decoder_transform;

/// End-to-end latency measurement.
pub mod latency;

/// LAN mDNS service discovery for `_camcraft._tcp.local.` (Stage 6).
pub mod discovery;

/// Linux `v4l2loopback` virtual camera sink (Stage 4+).
pub mod vcam;

/// Wi-Fi pairing identity and handshake.
pub mod pairing;

/// PipeWire / PulseAudio virtual microphone sink (Stage 7+).
pub mod vmic;

/// In-app GitHub Releases auto-updater and self-replace helper.
pub mod updater;

/// Pure-Rust Linux `usbdevfs` Android Open Accessory (AOA v1) transport.
pub mod usb_aoa;

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn bounded_channel_preserves_realtime_capacity() {
        assert_eq!(net::usb_loopback_addr(), "127.0.0.1:9876");
        let (tx, rx) = decoder::bounded_video_channel::<u8>();
        assert!(tx.try_send(1).is_ok());
        assert_eq!(rx.try_recv().ok(), Some(1));
    }

    #[test]
    fn local_interface_subnet_and_dual_nic_matching() {
        let mask_24 = Ipv4Addr::new(255, 255, 255, 0);
        let mask_16 = Ipv4Addr::new(255, 255, 0, 0);
        let ifaces = vec![
            net::LocalIpv4Interface {
                name: "eth0".to_owned(),
                ip: Ipv4Addr::new(192, 168, 1, 19),
                netmask: mask_24,
                is_multicast: true,
            },
            net::LocalIpv4Interface {
                name: "br-docker".to_owned(),
                ip: Ipv4Addr::new(172, 20, 0, 1),
                netmask: mask_16,
                is_multicast: true,
            },
            net::LocalIpv4Interface {
                name: "wlp2s0".to_owned(),
                ip: Ipv4Addr::new(192, 168, 1, 31),
                netmask: mask_24,
                is_multicast: true,
            },
            net::LocalIpv4Interface {
                name: "wlp2s0".to_owned(),
                ip: Ipv4Addr::new(192, 168, 1, 32),
                netmask: mask_24,
                is_multicast: true,
            },
        ];

        assert!(ifaces[0].contains_ip(Ipv4Addr::new(192, 168, 1, 7)));
        assert!(!ifaces[1].contains_ip(Ipv4Addr::new(192, 168, 1, 7)));

        let matched = net::matching_interfaces_for_target(&ifaces, Ipv4Addr::new(192, 168, 1, 7));
        let names: Vec<&str> = matched.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["wlp2s0", "eth0"]);

        assert!(
            net::matching_interfaces_for_target(&ifaces, Ipv4Addr::LOCALHOST).is_empty(),
            "loopback target must not bind to LAN/Wi-Fi interfaces"
        );
    }
}
