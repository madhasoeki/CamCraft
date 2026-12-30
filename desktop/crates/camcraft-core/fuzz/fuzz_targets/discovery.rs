//! Feeds arbitrary UDP payloads to the mDNS response parser, which accepts
//! packets from any device on the LAN.
#![no_main]

use camcraft_core::discovery::parse_mdns_response;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = parse_mdns_response(data);
});
