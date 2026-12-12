<div align="center">

<img src="assets/icon-512.png" width="120" alt="Nearwave icon">

# Nearwave

**Quick Share for the Mac.**<br>
Send files between your Mac and Android phones, like AirDrop. Nothing to install on the phone.

[![Download](https://img.shields.io/github/v/release/techsavvyomi/nearwave?label=download&color=5b8dff)](https://github.com/techsavvyomi/nearwave/releases/latest)
[![Platform: macOS](https://img.shields.io/badge/platform-macOS%2011%2B-1f6feb)](#install)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-dea584?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![License: MIT](https://img.shields.io/badge/license-MIT-3ddc84)](LICENSE)
[![Phone app: not needed](https://img.shields.io/badge/phone%20app-not%20needed-5b8dff)](#how-to-use-it)
[![GitHub stars](https://img.shields.io/github/stars/techsavvyomi/nearwave?style=social)](https://github.com/techsavvyomi/nearwave/stargazers)

<img src="docs/intro.gif" width="800" alt="Animation: Apple devices share only with each other, behind a wall, and an Android phone is left outside. The Nearwave logo appears, its waves break the wall, and the Mac and the Android phone send files back and forth.">

**[Download for Mac](https://github.com/techsavvyomi/nearwave/releases/latest)** · <a href="docs/intro.mp4">Watch the intro in HD</a>

</div>

## Why Nearwave?

AirDrop is great, as long as everything you own is made by Apple. Android phones have **Quick Share** built in, but the Mac doesn't speak it, so photos and files between a Mac and an Android phone end up going through cables, email or chat apps.

Nearwave teaches your Mac Quick Share. Your Mac shows up in the phone's Quick Share list like any other device, and your phone shows up on the Mac.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshot.png" alt="Nearwave's window: files to send, nearby phones, a Quick Share code and transfers in progress"></td>
    <td width="50%"><img src="docs/request.png" alt="A phone asks to share two files. Nearwave shows the files, the PIN, and Accept and Decline buttons"></td>
  </tr>
  <tr>
    <td align="center">Pick a nearby phone, or let one scan the code</td>
    <td align="center">Check the PIN, then accept</td>
  </tr>
</table>

## Features

- 📲 **Phone to Mac.** Share from any Android app with Quick Share and pick your Mac. Files go to Downloads. Text and links work too.
- 💻 **Mac to phone.** Drop files in, then click a nearby phone, or scan the code with the phone's camera.
- 🧭 **Built into Finder.** Share ▸ Nearwave sits right next to AirDrop. Or right-click ▸ Quick Actions ▸ Send with Nearwave.
- 🌐 **iPhones and everything else.** *Connect with a browser* shows a QR code for a page served by your Mac, which can send and receive files from any phone.
- 🔒 **Private.** Files go straight from device to device over your Wi-Fi, encrypted the Quick Share way. No account, no cloud, no tracking.
- 🦀 **Native and light.** A small app written in Rust.

## Install

### Download

1. Download the `.dmg` from the [latest release](https://github.com/techsavvyomi/nearwave/releases/latest). It runs on Apple Silicon and Intel Macs with macOS 11 or later.
2. Open it and drag **Nearwave** to **Applications**.
3. Open Nearwave. The first time, macOS blocks it, because Nearwave isn't notarized by Apple (that takes a paid developer account). Click **Done**, then open System Settings ▸ Privacy & Security, scroll down and click **Open Anyway**. On macOS 14 and earlier, right-click the app and choose **Open** instead.

When macOS asks, allow incoming connections and access to the local network. Nearwave adds itself to Finder: Share ▸ Nearwave (if it's missing, turn it on under Share ▸ Edit Extensions…) and right-click ▸ Quick Actions ▸ Send with Nearwave.

To remove it, quit Nearwave, move it to the Trash, and delete `Send with Nearwave.workflow` from `~/Library/Services`.

### Build from source

You need macOS 11 or later, [Rust](https://rustup.rs) and the Xcode command line tools (`xcode-select --install`). Then:

```sh
git clone https://github.com/techsavvyomi/nearwave.git
cd nearwave
./install.sh
```

That's it. `install.sh` builds the app (the first build takes a few minutes), puts it in your Applications folder, adds it to Finder and opens it.

On first launch, macOS asks to allow incoming connections and access to the local network. **Allow both.** Phones can't reach the Mac otherwise.

- **Update:** `git pull && ./install.sh`
- **Remove:** `./install.sh uninstall`

<details>
<summary>About the signing certificate</summary>

The first time, `install.sh` runs `make-signing-cert.sh`, which creates a code-signing certificate that exists only on your Mac and adds it to your login keychain. macOS remembers permissions per app signature, so signing every build with the same certificate means macOS doesn't ask again after updates. The first build with it may ask to let `codesign` use the key: enter your Mac password and click **Always Allow**.

You can delete it any time in Keychain Access ▸ login ▸ My Certificates ("Nearwave Local Signing"). Builds are then signed ad hoc, and macOS asks for permissions again after each update.
</details>

## How to use it

**Phone to Mac**

1. On the phone, share a photo or file and tap **Quick Share**.
2. Pick your Mac.
3. On the Mac, check that the PIN matches and click **Accept**.

**Mac to phone**

1. Drop files on Nearwave, or in Finder use **Share ▸ Nearwave**.
2. Click your phone under **Send to**, or scan the code with the phone's camera. Quick Share opens on the phone and the files arrive.

Both devices need to be on the same Wi-Fi.

## FAQ

<details>
<summary><b>My phone isn't listed on the Mac</b></summary>

Use the code next to your files: scan it with the phone's camera. That works with every phone that has Quick Share. Phones also show up in the list while their Quick Share screen is open, if:

- **They share with Everyone.** A phone set to "Contacts only" or "Your devices" sends its name encrypted, so only its contacts can read it. Nearwave counts these as hidden. On the phone, open Quick Share settings and choose **Everyone**. Samsung turns this off again after 10 minutes.
- **They don't wait for Bluetooth.** Some phones only announce themselves on Wi-Fi after a Bluetooth LE signal that a Mac app can't send. For these, the code is the way.
</details>

<details>
<summary><b>My Mac doesn't show up on the phone</b></summary>

- Keep Nearwave open; the Mac is visible while it runs.
- Check that both devices are on the same Wi-Fi network. Guest networks and many office networks stop devices from seeing each other.
- Check that macOS allows Nearwave incoming connections (System Settings ▸ Network ▸ Firewall) and local network access (Privacy & Security ▸ Local Network).
</details>

<details>
<summary><b>Nearwave isn't in the Share menu</b></summary>

Open Share ▸ Edit Extensions… and turn Nearwave on.
</details>

<details>
<summary><b>Does it work with iPhones?</b></summary>

iPhones don't have Quick Share, so use **Connect with a browser**: the iPhone scans the code and opens a page served by your Mac, where it can send and receive files.
</details>

## How it works

Nearwave implements Google's Quick Share protocol (formerly Nearby Share) from scratch:

- **Discovery:** an mDNS service, `_FC9F5ED42C8A._tcp`, that carries the device's name and type.
- **Secure channel:** a UKEY2 handshake with P-256 keys, then AES-256-CBC with HMAC-SHA256.
- **Transfer:** protobuf frames that describe the files and carry them in chunks.
- **Mac to phone by code:** the code is a Quick Share link with a public key. A phone that scans it announces itself in a way only the Mac can recognise. The Mac finds it and signs the connection with the code's key, so the phone takes the files without asking.

The window is drawn with [egui](https://github.com/emilk/egui). The Share menu entry is a small Swift extension that hands files to the app.

| Path | What it does |
| --- | --- |
| `src/main.rs` | The window |
| `src/quickshare/` | The protocol: `discovery.rs` (mDNS), `conn.rs` (UKEY2, encrypted frames), `inbound.rs` (receiving), `outbound.rs` (sending), `crypto.rs`, `wire.rs` |
| `src/server.rs` | The browser page's server and the shared app state |
| `src/handoff.rs` | Files from Finder and second launches, into the Send tray |
| `share/` | The Share menu extension (Swift) |
| `web/` | The browser page |
| `assets/` | The icon and the intro animation, drawn in code |

`cargo test` runs the tests, including two copies of Nearwave talking Quick Share to each other.
`./release.sh` builds the release download: one app for Apple Silicon and Intel Macs, in a disk image.

## Contributing

Bug reports and pull requests are welcome. If your phone doesn't work with Nearwave, open an issue with its make, model and Android version.

If Nearwave saves you a cable, **give it a ⭐**. It helps other Mac and Android users find it.

## Credits

- [NearDrop](https://github.com/grishka/NearDrop) by grishka, whose notes on the Quick Share protocol (public domain) made this possible.
- The `.proto` files in `proto/` are Google's, under the Apache License 2.0.

## License

[MIT](LICENSE), except the files in `proto/` (Apache License 2.0).

Nearwave is an independent project. It isn't affiliated with or endorsed by Google, Samsung or Apple. Quick Share and Android are trademarks of Google LLC. Mac, iPhone and AirDrop are trademarks of Apple Inc.
