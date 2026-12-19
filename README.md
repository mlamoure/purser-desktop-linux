# Purser for Linux

Review transactions, track bills and check your balance forecast from your Linux desktop.
This early preview connects to your [Purser server](https://github.com/mlamoure/purser).
Edits sync to your other devices.

[Download the Flatpak](https://github.com/mlamoure/purser-desktop-linux/releases) · [Client guide](https://mlamoure.github.io/purser/how-to/clients/)

![Overview with a year of net worth and bills that need attention, using Omarchy’s Tokyo Night theme](screenshots/tokyo-night-overview.png)

*Overview in Omarchy’s Tokyo Night theme. Both screenshots use demo accounts.*

<details>
<summary>See Bills &amp; income in Catppuccin Latte</summary>

![Bills and income with an expanded paycheck schedule and upcoming transfers](screenshots/catppuccin-latte-bills.png)

</details>

## Install the preview

You'll need Flatpak, Wayland or X11 with Vulkan support, and a **Purser HTTPS address trusted by
both your desktop and browser**. If you use Purser's built-in certificate,
[set up a reverse proxy](https://mlamoure.github.io/purser/how-to/reverse-proxy/) before signing in.

Download the [Flatpak](https://github.com/mlamoure/purser-desktop-linux/releases) matching your
server version and the architecture shown by `uname -m` (`x86_64` or `aarch64`). In your download
folder, replace `VERSION` with the number in the filename and run these commands.

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user "./purser-VERSION-$(uname -m).flatpak"
flatpak run io.github.mlamoure.Purser
```

## Connect to your server

1. In Purser on the web, open **Settings → Agents & API → Signed-in devices**.
2. Under **Connect a device**, select **Copy link**. Paste it into **Connect** in the Linux app.
3. Check the server address. If asked, match the fingerprint against `purser admin connect-link`
   on the server. Stop if it differs or your browser shows a certificate warning.
4. Sign in through your browser, then return to the app.

## Feedback

[Report a problem](https://github.com/mlamoure/purser-desktop-linux/issues) with your desktop
environment, app and server versions, and steps to reproduce it. For logs, press `Ctrl+K` and
choose **Copy logs**. Remove financial details, connection links and credentials before sharing.

Purser sends no telemetry or crash reports.

[PolyForm Noncommercial 1.0.0](LICENSE)
