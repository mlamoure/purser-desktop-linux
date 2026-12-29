# Purser for Linux

Review transactions, track bills, manage budgets and investments, and administer Purser from your Linux desktop.
It connects to your [Purser server](https://github.com/mlamoure/purser).
Edits sync to your other devices.

[Download the Flatpak](https://github.com/mlamoure/purser-desktop-linux/releases) · [Client guide](https://mlamoure.github.io/purser/how-to/clients/)

![Overview with a year of net worth and bills that need attention, using Omarchy’s Tokyo Night theme](screenshots/tokyo-night-overview.png)

*Overview in Omarchy’s Tokyo Night theme. Both screenshots use demo accounts.*

<details>
<summary>See Bills &amp; income in Catppuccin Latte</summary>

![Bills and income with an expanded paycheck schedule and upcoming transfers](screenshots/catppuccin-latte-bills.png)

</details>

## Install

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

If your server is new, enter its HTTPS address or connection link. Verify the
server first, then use the setup code from its log to create the first administrator.
Sign in and open **Settings → Setup** to record the encryption key, connect a feed,
map bank accounts, import a file or connect an agent.

Check the account and device before granting access in the browser. An approved
device can use your role, including user management and API token creation for
administrators. If your server still requires a browser for those actions, update it
and sign out and back in to review the new permissions. Changing your password
from Linux signs out every device, including this one.

## Find your way around

- Use **Transactions** to filter across accounts, select rows or review categories.
  **Search** opens matching rows in their register. Press **Ctrl+K** to switch pages.
- Open an account to reconcile it to its online balance or a statement, manage its feed or review a
  correction.
  In **Needs attention**, choose **Inspect transactions** to compare rows and **Back** to return.
- Open **Spending** or **Budgets** for period totals. Use **Investments** for holdings,
  performance, allocation, lots, sales estimates and tax reports.
- **Import** accepts CSV, QIF and Quicken for Mac data. Review the mapping and preview
  before committing. For broker lot data, use the lot import in **Investments**.
- **Settings** contains categories, rules, bank feeds, market data, devices and agent
  access. The server enforces your account permissions.

## Feedback

For questions and help, join the [Purser Discord](https://discord.gg/4YnFWRaSvq).

[Report a problem](https://github.com/mlamoure/purser-desktop-linux/issues) with your desktop
environment, app and server versions, and steps to reproduce it. For logs, press `Ctrl+K` and
choose **Copy logs**. Remove financial details, connection links and credentials before sharing.

Bug reports and ideas help the most today. Code contributions will open once contribution terms
are published. Until then, a pull request is read as a proposal: it isn't merged, but what it
proposes may be built here, with credit to you in the release notes.

Purser sends no telemetry or crash reports.

[PolyForm Noncommercial 1.0.0](LICENSE)

Required Notice: Copyright (c) 2026 Mike Lamoureux
