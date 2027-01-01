# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `0.0.x` (Latest Release) | Yes |

## Threat Model & Local-First Design

- **Local-only media transport:** CamCraft streams video and audio exclusively over USB (`adb forward` on `127.0.0.1:9876`) or your local Wi-Fi LAN. No video or audio leaves your network.
- **Wi-Fi connections need approval on the phone:** A PC that connects over the LAN must prove it owns its key, and you approve it once on the phone after comparing a 4-digit code. Until then the phone sends no device details, video or audio. Remove a PC at any time under **Settings → Approved PCs** in the Android app. The PC keeps its private key in `~/.local/share/camcraft/pairing_key.pk8` (Linux) or `%LOCALAPPDATA%\CamCraft\pairing_key.pk8` (Windows); anyone who copies that file can connect as that PC.
- **Wi-Fi traffic is not encrypted:** Someone who can capture or redirect traffic on your network may still see or alter the stream (`docs/PROTOCOL.md` §6.6). On networks you do not trust, use USB and stop the Wi-Fi server. USB (AOA and `adb forward`) does not use pairing, so other programs on a PC with an active `adb forward` can reach the stream. Direct USB (AOA) sessions do **not** open the LAN socket or advertise mDNS; pressing Start runs the Wi-Fi server unless a CamCraft USB accessory that already has USB permission is attached. Connecting USB does **not** stop a Wi-Fi server that is already running: its listener and mDNS advertisement stay up (LAN clients are refused only while the USB session is active) and approved PCs can connect again once the USB session ends, so stop the Wi-Fi server before switching to USB on an untrusted network.
- **Verified in-app updates:** Desktop (`camcraft-gui` / `camcraft-cli`) and Android release updates query GitHub Releases over HTTPS and verify downloaded payloads against `SHA256SUMS.txt` before installing.

## Reporting a Vulnerability

Please **do not** open public GitHub issues for security vulnerabilities.

Instead, report vulnerabilities privately via:
1. **GitHub Private Vulnerability Reporting** under the **Security** tab of `madhasoeki/CamCraft`, or
2. Emailing `ramadhan.kpj@gmail.com` with steps to reproduce and impact details.

We aim to acknowledge reports within 72 hours and coordinate a fix before public disclosure.
