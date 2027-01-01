<p align="center">
  <img src="packaging/linux/io.github.mlamoure.Purser.svg" width="80" alt="">
</p>

<h1 align="center">Purser for Linux</h1>

<p align="center">
  <strong>Your finances in a native Linux app: fast, made for the keyboard, and in your desktop's own theme.</strong>
</p>

<p align="center">
  <a href="https://github.com/mlamoure/purser-desktop-linux/releases/latest">Download</a>
  ·
  <a href="#get-purser-for-linux">Install</a>
  ·
  <a href="https://mlamoure.github.io/purser/how-to/clients/">Apps guide</a>
  ·
  <a href="https://discord.gg/4YnFWRaSvq">Discord</a>
  ·
  <a href="https://github.com/mlamoure/purser-desktop-linux/issues">Report a problem</a>
</p>

<p align="center">
  <a href="https://github.com/mlamoure/purser-desktop-linux/releases/latest"><img src="https://img.shields.io/github/v/release/mlamoure/purser-desktop-linux?label=release" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-free%20for%20personal%20use-blue" alt="Licence: free for personal use, PolyForm Noncommercial 1.0.0"></a>
  <a href="#get-purser-for-linux"><img src="https://img.shields.io/badge/Flatpak-x86__64%20%7C%20aarch64-blue" alt="A Flatpak for x86_64 and aarch64"></a>
  <a href="#get-purser-for-linux"><img src="https://img.shields.io/badge/desktop-Wayland%20%7C%20X11-blue" alt="Runs on Wayland and X11"></a>
</p>

<p align="center">
  <img src="screenshots/tokyo-night-overview.png" width="900" alt="Purser for Linux in a dark theme. Overview shows a year of net worth as a chart, with assets and liabilities above it, and a list of what needs attention below it: two late bills, each with buttons to find the payment, change its date or skip it. A bar at the bottom shows the keys for the page.">
</p>

<p align="center">
  <em>Overview in Omarchy's Tokyo Night theme. Demo data.</em>
</p>

Purser for Linux is the desktop app for [Purser](https://github.com/mlamoure/purser),
the self-hosted replacement for Quicken that works with your own AI agent. It
covers every page of the web app: accounts and registers, bills, budgets,
forecasts and investments. It connects to your own Purser server, so a change
you make here shows in the web app and on your other devices.

## Why use the app

- **Made for the keyboard.** Move through a register, edit a transaction and
  act on what needs attention without the mouse. `Ctrl+K` takes you to any
  page, account or command, and a bar at the bottom shows the keys for where
  you are.
- **It looks like your desktop.** On Omarchy the app takes your current theme
  and changes with it. On GNOME, KDE Plasma and other desktops it follows light
  or dark, and your accent colour where the desktop gives one.
- **Fast with a long history.** The app is native and drawn by your graphics
  card. A register with tens of thousands of transactions scrolls smoothly.
- **Your agent beside your work.** Ask your agent about the page you are on,
  or have it change something, in a panel beside it. The agent is optional,
  and the app has no AI of its own.
- **Always in step.** The app updates while it is open, as your bank feed
  syncs or someone edits from another device.

<p align="center">
  <img src="screenshots/catppuccin-latte-bills.png" width="900" alt="Purser for Linux in a light theme. Bills and income lists what is scheduled in each account: a paycheck every two weeks, opened to show its next three dates, then a power bill, a card payment that pays the balance, and rent.">
</p>

<p align="center">
  <em>Bills &amp; income in Catppuccin Latte. Demo data.</em>
</p>

## What you can do

- **Work in the register.** Enter, edit and split transactions, confirm the
  matches Purser recommends, and search every account at once.
- **Clear what needs attention.** Late bills, matches, transfers and
  uncategorized transactions are in one list, each with the actions that
  resolve it.
- **Follow bills and income.** Schedule what repeats, see each next date, and
  see the forecast on an account's chart.
- **Reconcile an account** to its online balance or a statement by ticking
  what the figure includes.
- **Budget and see your spending** by category and period.
- **See your investments.** Holdings, lots, performance, allocation against a
  target mix, an estimate of a sale before you make it, and tax reports.
- **Follow loans and property.** Try an extra payment on a loan, or follow the
  equity in a home.
- **Import your history** from a CSV, QIF or Quicken for Mac file, with a
  preview before anything is saved.
- **Manage your server** from **Settings**: bank feeds, categories, rules,
  users, devices and agent access.

## Get Purser for Linux

You'll need:

- A Linux desktop with Wayland or X11, a Vulkan driver, and Flatpak.
- A Purser server of the same version as the app. Each release says which
  server version it needs.
- **An HTTPS address for that server that both your desktop and its browser
  trust.** You sign in through the browser. If your server uses Purser's
  built-in certificate, set up
  [your own HTTPS reverse proxy](https://mlamoure.github.io/purser/how-to/reverse-proxy/)
  or [Tailscale](https://mlamoure.github.io/purser/how-to/tailscale/#connect-the-purser-apps)
  first.

Download the Flatpak from the
[releases](https://github.com/mlamoure/purser-desktop-linux/releases) for the
architecture that `uname -m` shows (`x86_64` or `aarch64`). In your download
folder, replace `VERSION` with the number in the file's name and run:

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user "./purser-VERSION-$(uname -m).flatpak"
flatpak run io.github.mlamoure.Purser
```

To update, update your server first, then install the new Flatpak over the old
one.

## Connect to your server

1. In Purser on the web, open **Settings → Agents & API → Signed-in devices**.
   Under **Connect a device**, choose **Copy link**.
2. Paste the link into **Connect** in the app and check that the server address
   is yours.
3. If the app shows a fingerprint, compare it with the one that
   `purser admin connect-link` prints on the server. **Stop if it differs or
   your browser shows a certificate warning.**
4. Sign in through your browser and check the account and the device before
   you allow it: the device can then do what your account can. Return to the
   app.

On a new server, enter its HTTPS address or its connection link instead, and
use the setup code from the server's log to create the first administrator.
**Settings → Setup** then takes you through the rest: your encryption key, a
bank feed, your accounts and your agent.

## Your records stay yours

Purser for Linux talks only to your own Purser server. It has no AI of its own
and sends nothing anywhere else: no telemetry, no crash reports. Your sign-in
is kept in your desktop's keyring, such as GNOME Keyring or KWallet. Without
one, you sign in each time you open the app.

## Contributing

Pull requests, bug reports and ideas are all welcome.

Purser for Linux is developed in a private repository and published here one
release at a time, so a pull request isn't merged with GitHub's button. It is
reviewed, applied there, and closed here when the release that carries it is
out. The release notes credit you.

By opening a pull request you agree that:

- the contribution is your own work, or you have the right to submit it;
- you keep its copyright, and it is licensed under this app's licence, the
  [PolyForm Noncommercial License 1.0.0](LICENSE);
- Mike Lamoureux may also license it on other terms as part of Purser, for
  example to give someone permission for commercial use.

## Help and licence

The [apps guide](https://mlamoure.github.io/purser/how-to/clients/) has more on
installing and connecting. For questions and help, join the
[Purser Discord](https://discord.gg/4YnFWRaSvq), where new releases are
announced too.

[Report a problem](https://github.com/mlamoure/purser-desktop-linux/issues)
with your desktop environment, your app and server versions, and the steps to
reproduce it. For logs, press `Ctrl+K` and choose **Copy logs**. Remove
financial details, connection links and credentials before you share anything.

[PolyForm Noncommercial 1.0.0](LICENSE): free for personal use.

Required Notice: Copyright (c) 2026 Mike Lamoureux
