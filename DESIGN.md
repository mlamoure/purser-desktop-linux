# Purser for Linux — Design

Ground truth for this client. The behaviour every Purser app shares (pages, words, flows, the API)
is defined once in the Purser server's DESIGN.md "Clients" section
(server issue #1329). This document records what is **specific to Linux**
and how this app builds it. If the two disagree, the server's DESIGN.md wins on shared behaviour;
raise the conflict instead of diverging.

How a feature of the shared design becomes a Linux screen (controls, values, forms, tables,
menus, navigation, feedback, what differs by desktop) is §17, the design language. Read it before
designing or changing any screen.

Beta mock-ups (Omarchy and GNOME) are linked from server issue #1329.

## 1. What this app is

A native Linux desktop app that is the person's window onto their own AI agent, with their
financial picture as the context. Owner (2026-12-13): "the Purser app is really an interface to
their personal agent, just giving them the financial picture context so that they can use a UI to
ask the financial questions."

- The **Agent Purser UI integration** (server #1266) is the centre: ask from any screen or row, the
  focused item travels with the question, answers and change requests show live.
- The app never talks to the agent. It talks only to the person's Purser server: the public REST
  API and the `/live` socket.
- **A published product.** Built for every Linux desktop, not one household's setup.

## 2. Stack

| Part | Choice | Notes |
|---|---|---|
| Language | Rust (stable) | |
| UI | GPUI as `gpui-pre` =0.3.16 with `gpui-pre-platform` =0.3.16 (crates.io snapshots of Zed's GPUI at zed@344bcda) | Zed's GPU UI framework; Wayland and X11; renders through wgpu, on Vulkan; accessibility through AccessKit (`accesskit_unix`, AT-SPI) |
| Components | `gpui-component` =0.13.0 (gpui-component@24bbe05), with `gpui-kit-assets` =0.13.0 | Inputs, menus, tables, the header bar, and the `plot` layer for charts (§9; its `decimal` feature, so the plot scales take exact `rust_decimal` amounts). It is built on `gpui-pre`, which is why the app pins `gpui-pre` rather than the `gpui` crate |
| HTTP | `reqwest` + `rustls` (aws-lc-rs provider, L21) with a custom verifier | Verifier trusts exactly the pinned Purser CA, or the system's roots through `rustls-native-certs` (§3) |
| Live socket | `tokio-tungstenite` (framing only) over `tokio-rustls`, with the same verifier as the HTTP reads (`Server::socket_tls`) | §4 |
| API client | Generated from the server's `openapi.json` | Regenerated per server release; drift is a compile error |
| Desktop services | XDG portals via `ashpd` | OpenURI (sign-in), Settings (colour scheme, accent), FileChooser |
| Secrets | `oo7` 0.6: the Secret Service (GNOME Keyring, KWallet, …) on the host, the Secret portal inside the Flatpak, and the Secret Service again inside the Flatpak when no portal backend serves Secret (wlroots desktops such as Hyprland, by default; `secrets.rs` does the fallback oo7 0.6 skips, oo7 0.7 has it) | Refresh tokens only; never on disk in clear (L23). 0.6 shares GPUI's `ashpd` 0.13 and `zbus` 5; its `async-std` feature keeps zbus on async-io |
| Money | Decimal strings end to end (`rust_decimal` where arithmetic is needed) | Never `f32`/`f64` for money |

The GPUI spike (§11, issue #2) confirmed the UI and components rows, the HTTP row's pinned-CA
verifier, and the OpenURI and Settings portals on Omarchy-style Hyprland, KDE Plasma, GNOME and
Sway; issue #4 added the Secret Service and system trust, issue #5 the live socket. The
generated API client and the FileChooser are not exercised yet. Exact versions are pinned in `Cargo.toml` (`=`) and `Cargo.lock`; a bump is its own pull
request with the desktop suite green.

## 3. Connecting and signing in

Server designs: #1330 (OAuth grants) and #1332 (Purser's own certificate authority and pairing).
The client is the pre-registered public client `purser-linux`.

1. **Connect.** The person opens or pastes a connection link from the web app (Settings →
   Signed-in devices → Connect a device): `purser://connect?url=https://host:8443&fp=sha256:…`
   (Purser's own CA), or `purser://connect?url=https://host&trust=system` when Purser's public
   address is already HTTPS. An `https://` address (or a bare `host[:port]`) can be pasted too and
   uses system trust. The desktop opens a link by starting the app with it (`Exec=… %u`,
   `MimeType=x-scheme-handler/purser`, packaging #13); a second start hands its link to the
   running app over a socket in `$XDG_RUNTIME_DIR/purser-desktop/` (in the Flatpak, the
   app's shared `$XDG_RUNTIME_DIR/app/<app id>/`) and exits (L24).
   **Plain `http://` is refused**, whatever the network, with a drawn message.
2. **Check.** The app reads `/.well-known/oauth-authorization-server` over HTTPS with the link's
   trust: the issuer must be the address the app connected on (RFC 8414 3.3) and every endpoint
   on it; the version window is checked from `purser_version` and
   `purser_oldest_client_version` (§12; every build carries the workspace CalVer, so it always
   applies). A server that does not present the link's CA is refused ("did not present the
   certificate authority in this link"); system trust that does not trust the certificate is
   refused.
3. **Confirm, then pin** (L22). Pairing is trust on first use over the home network, so for
   Purser's own CA the Connect screen shows the server address, the CA fingerprint exactly as
   `purser admin connect-link` and the server log line `https port ready authority=…` print it
   (Orca reads it in groups of four), and the server's version, and asks "Is this your Purser
   at host:8443?" before anything is saved. "Trust this server" pins the CA for that address;
   Cancel (Esc) pins nothing. A system-trust server needs no comparison and is paired after the
   check. The pairing (address, trust, fingerprint, device name; nothing secret) is
   `$XDG_CONFIG_HOME/purser-desktop/server.toml`. A new link for another server replaces the
   paired one after the same confirmation (one server per install, item 8).
4. **Sign in.** The device name (asked once, default the host name, shown on the server's
   Signed-in devices list), then "Sign in with your browser": the system browser through the
   OpenURI portal at `/oauth/authorize` with code + PKCE S256 + `state` + `device_name`; the
   app listens on `http://127.0.0.1:<any port>/callback` and checks `state` and the `iss` the
   server sends back (RFC 9207). Password and OIDC look identical to the app: both are Purser's
   own sign-in page, then its consent line "Purser for Linux on ⟨device⟩ will act as you".
   Cancel (Esc) stops waiting.
5. **Tokens** (`grant.rs`). The access token (15 minutes) is in memory only. The rotating
   refresh token is in the keyring, one item per server address (the grant is per address:
   the OAuth issuer is the address the app connected on), written before the new access token
   is used, so a restart never finds a spent one. Rotation has no grace window, so the app
   **refreshes one request at a time**: every request reads the token under one lock and a
   refresh holds it, so requests queue while it runs; it refreshes ahead of expiry; a 401
   refreshes only if nobody already has since that request read its token (a generation
   number), then retries once. The `/live` socket (§4) follows `Grant::watch` and sends
   `{"type": "auth", "token": …}` after each refresh; a socket closed with 4401 calls
   `Grant::unauthorized` with its generation, as a REST 401 does. With no keyring the sign-in
   is kept in memory only and the Connect screen and status line say so (L23).
6. **Signed out by the server.** `invalid_grant` from the token endpoint (the device was signed
   out in Purser, the grant expired, or a refresh token was presented twice) deletes the stored
   token and returns the app to the sign-in step with the server kept and a sentence saying
   why. **Sign out** in the app revokes the grant at `/oauth/revoke` and does the same.
   **Sign in again…** asks first and then does what Sign out does: for a device whose sign-in is
   older than the server's question about the person's role, so it may not act as an
   administrator until the person signs in again and chooses Allow (L113).
7. **Identity changed** (L22). If a paired server ever presents another CA, the app stops: "This
   server's identity changed", both fingerprints, **Try again** (an intercepting network may
   have been the cause) and **Re-pair this server**, which forgets the pairing and asks for a
   new link from the server's own page. The presented CA is never accepted, silently or by a
   click. A restart with a stored sign-in checks the pin before refreshing.
8. Several servers are not in the beta: one server per app install.

The Connect screen takes the window's place of sidebar, agent bar, page and panel until the app
is signed in; the status line stays. Its keys: Tab between the controls, Enter submits the field
it is in, Esc goes back; the page and agent commands do nothing there.

## 4. Live updates

Server design: #1331 (its `docs/reference/live.md` is the protocol). One `/live` WebSocket per app,
opened after sign-in at `wss://<server>/live` over the same TLS as every read (the pinned CA,
or system trust).

- **Authentication.** The first frame is `{"type": "auth", "token": …}` (never the URL), then the
  server answers `ready`. A refreshed token goes out in a new `auth` frame on the same socket,
  never sooner than 2 seconds after the last (`auth_too_soon`); subscriptions carry over. The app
  refreshes a minute before the access token ends. `auth_required` (the token was replaced) is
  answered within the 30-second window: with the token the app has if it arrived in the last
  25 seconds (the server saw the app's own refresh), otherwise after a refresh (L19). Every
  refresh goes through the grant (§3 item 5): one at a time, and a generation already replaced
  is not refreshed again, so the socket and the REST reads never present a spent token.
- **Subscriptions.** Each visible view subscribes to the REST reads it shows and unsubscribes when
  it closes; a page kept for Back or Forward (L80) stops reading while it is out of sight and
  catches up when it is shown again, with its last ETags, so a write reaches the page on screen
  first (L112); the agent panel subscribes to its thread reads (#8). The session subscribes to the
  accounts (sidebar balances) and Needs attention reads. A read the socket refuses (`not_live`,
  `too_large`, `too_many`, …, or a frame over 16 KiB) is read over REST every 30 seconds instead.
- **The register** reads its first 50 rows, then a page (200 rows) at a time as rows come into
  view, and subscribes to its first page and the pages in view (at most three more, once the
  scroll rests); each answer replaces that page's rows and glows what changed. An answer whose
  total moved means the offsets shifted: the pages out of view are read again as they come back
  (L46, replacing L20's head page). An account opened again shows the first pages kept from its
  last visit at once, reads its first page again and glows what changed meanwhile (L56).
- **Shared reads.** The lists every account page uses (the ledger's today, the categories and
  accounts by path, the connections, whether AI categorization is set up, the proposed matches)
  are watched once for the app, not per visit (L56).
- **Reconnect.** The app resubscribes with its last ETags (the server answers `unchanged` or a
  fresh snapshot; it keeps no history). A dropped socket is retried after 1 second doubling to 30;
  a socket replaced by a newer one of the same token (4429) after 30 seconds doubling to 5 minutes;
  1008 or 1009 (the server refused a frame the app sent) no sooner than 30 seconds. `refetch`
  asks again with the last ETags. A socket down for 30 seconds polls its reads as the fallback
  does until it is back.
- **4401** (the token expired or was revoked): the socket stays closed and the app refreshes once;
  a refused refresh (`invalid_grant`) returns to sign-in with the server kept (§3 item 6, L19).
- **Fallback.** If the socket cannot be opened (a proxy refuses the upgrade), the app polls the
  same reads every 30 seconds, keeps trying the socket as above, and the status line says "Live
  updates unavailable, refreshing every 30 seconds". Its other words: "Live updates: on",
  "connecting", "reconnecting", "off" (signed out).
- **Glow** (server decision 285). A row whose shown values changed glows for about 4 seconds and
  shows its previous values struck through; a new row glows; a row a `changed` notice names glows
  even when nothing it shows changed, and carries the agent's name (in the agent colour) when the
  writing token held a claimed agent request. A bulk notice refreshes without glowing; a notice no
  update follows within a second glows its named rows on its own, and a row it names that the view
  does not hold yet keeps the notice, with the agent's name, for the update that brings it (up to
  5 seconds, L53); the first answer after opening a view only catches up, without a glow. The glow
  fades in the accent colour; with reduced motion (portal setting) the tint is steady and nothing
  animates. A glowing row's accessible name adds
  "just changed" (and "by {agent}") and its previous values ("was …").
- **Until #4:** the refresh token is held in memory only; #4 moves it to the Secret Service.
- **The agent integration reads through one seam**, `reads` (§16): a view watches a REST GET
  path and gets its body now and whenever it changes. Signed in, its source is the live client
  (the subscriptions above, with REST polling for what the socket refuses); over the in-memory
  fake server (synthetic data, tests) it polls every watched path every 30 seconds.

## 5. Native pages and workflows

The sidebar opens Overview, Needs attention, Bills & income, Transactions,
Spending, Investments, Budgets, Import and Settings. The account list, account
pages, Search and the agent integration remain available across these pages.
The web app defines shared behavior. Use the server API directly for each
operation. Browser handoffs remain part of sign-in and provider consent.

- Transactions and Search share filters and register actions. A selection retains
  its originating view until Back or navigation elsewhere. Account options cover
  feed settings, type and visibility, statements, loans, equity and holdings.
- Spending and Budgets use server totals; their account and date filters are
  `kit::filters` (L99). A budget is one table whose amounts are edited in their
  cells (L100). Investments shows the portfolio,
  its originating view until Back or navigation elsewhere. Account options is a
  menu anchored to its button (rename, type, minimum balance or credit limit,
  statement day, loan terms, kind and tax type, holdings, feed settings,
  reconcile, merge, hide, close or reopen), each form in the side sheet (L90). A
  loan's page shows its terms, figures, payoff chart and what-if (L91), a
  property's its facts, secured loans and equity (L92), between the header and
  the register.
- Spending and Budgets use server totals. Investments shows the portfolio,
  account and holding views, performance, allocation and targets, lots, vesting,
  sale estimates and tax reports. CSV and report exports use a native save dialog.
- Import takes a CSV, QIF or Quicken for Mac file from the file chooser or dropped
  on the window, with preview and explicit commit (L107). Broker lot imports belong
  to Investments.
- Connect checks setup on the verified HTTPS origin. Setup and password reset
  discard the temporary browser session and use the ordinary PKCE flow. Settings
  is a list of sections beside the chosen one (L102): connections, categories and
  rules, market data, agent configuration, your account, and for administrators
  general settings, users, security and the audit log. A member sees only the
  sections a member may open; the server applies the person's permissions
  (server decision 420).

### The account page and register (issue #7)

The web page (`pages/AccountRegister.tsx` and `components/register/`: `AccountHeader`,
`BalanceSummary`, `RegisterTable`, `RegisterRow`, `AddTransaction`, `RowHistory`, `VoidForm`,
`SearchHelp`, `lib/registerViews.ts`) control for control. The UI-free part is `register/`
(the reads, views, the paged window, what a row shows and offers, the forms, the words, a
synthetic stand-in); the page is `pages/account/`; the row editor other pages reuse is
`pages/editor.rs` (L47).

The page has one scroll region, the register (issue #50, L55): the header, the summary band, the
chart, the tabs, the filters and the column heads stay at the top, Not cleared's total and the
footer at the bottom, and the register fills the window between them. The chart is the short
chart with its figures beside its plot, shown by default: a 1,000 px window shows it and eight
register rows (L86). It folds (Show chart / Hide chart at the end of the views' tab bar, `g`),
and a window too short for it and eight register rows starts with it folded. The web keeps its
single document scroll; the data and controls are the same. A loan's or an asset's page, whose
cards (terms, payoff with its what-if, equity) come before the register, scrolls as one instead:
the header, the cards, the chart, the tabs and filters, then the register, as tall as its rows
and at most the window; a loan with terms shows its payoff chart and no balance chart or Show
chart, as the web (L86).

| Web control | Linux |
|---|---|
| Breadcrumb Accounts › name, the name with hidden and closed badges; a brokerage account's kind and tax type badges | The page header (`kit::page_header`, L86): Back and Forward, Accounts (a link to the app's Accounts list) › the type's icon, the name, its favorite star, its badges and the brokerage pills ("Brokerage", "Taxable"); hiding or closing the account on screen keeps its page, which shows the badge (L72) |
| The star beside the name: Add to favorites, Remove from favorites (purser#1580) | The same star, words and places; also `f` and the palette. Outlined when off, filled in the accent when on; a refusal is said where Hide's is. None on an account that is not a real one, or with a server that has no favorites (L122) |
| The type's icon, naming the type on hover and focus; labelled fields saying only what is set: Synced through and Last synced, or Transactions: Entered by hand; Holdings from (brokerage); Minimum balance; Statement closes (purser#1489) | The same icon (the Accounts list's), fields and words (`register::words::type_name`, `fields`), as the header's one line of facts ("Synced through SimpleFIN · Last synced …", "Entered by hand"); the icon is a tab stop whose name shows while focused (L58) |
| Sync now (the account's connection) and its result line | A button at the end of the facts line, the palette's "Sync now"; the same result words (`accounts::sync_line`) under the header |
| Balance (an account without the summary band), with "cash … + holdings as of …" for a brokerage account | The same, at the header's right before Account options |
| Account options ▾: a menu of the account's options (Rename…, Account type…, Loan terms…, Set or Change minimum balance…, Set or Change credit limit…, Statement closing day…, Kind and tax type…, Holdings…, Bank feed settings… for an administrator, Hide or Unhide, Close…; Reopen… on a closed account), each opening its editor in a panel under the header | The same menu (`kit::menu`, L90), under its button, also on a right-click on the button, the Menu key and Shift+F10, with Secured by…, Starting balance from bank… (a fed bank account), Reconcile… and Merge split entries… that the Linux page had; F2 is Rename. Each editor is the side sheet with labelled fields (`options.rs`): Rename's path behind "Change the path…", the minimum balance and credit limit with their explanation and Clear, the statement day with "Use suggested day N" and Clear, the switches with the web's help words, a switch with consequences asking first (L72); Close shows the live balance, the final balancing transaction and a searchable category, in the destructive colour; Hide and Unhide act at once; Reopen asks first in the web's words |
| Add transaction | The page's main action, at the header's right end (`n`); on a loan or an asset its card's Record is the main action and Add transaction a standard button (L91, L92) |
| A loan (`AssetPanel`, `LoanSummary`, `LoanPayoffCard`): the terms line (rate, payment, next due, start and term, Secured by), Record balance, Change balance, Edit terms; the four figures; Payoff: the chart (recorded, your schedule, required payments, a what-if, the original schedule; balance and interest), the comparison table, the what-if (extra each payment, one-time payment on a date, recast, an adjustable rate) updating as you type, "Change your payments under Bills & income"; a loan without terms: what the balance is and Add loan terms | The same, between the header and the register (`loan.rs`, L91): Record balance… is the page's main action (`r`), the what-if sits beside the chart where the window has room and under it where it has not, and asks 250 ms after typing pauses; the chart is the chart kit's (`charts::payoff`): a list of sampled days with its day card, a past month opening the register on that month (Enter or a click) |
| Loan terms (`LoanTermsForm`): kind, amounts, dates, payments, principal and interest, interest category, how interest is charged, fixed or adjustable with its settings, special periods, the rate periods with Edit and "+ Rate change", Delete terms | The side sheet: the same fields, the interest category a searchable list, the rate periods a table with Edit…, Add rate change… and Delete terms… (which asks first); a rate change opens its own sheet with Delete rate change… (asking first, as every delete) |
| A property (`AssetPanel`, `EquityCard`): kind and acquired, value last stated with its reminder and the stale-value warning, money put in and the gain, equity; Record value, Change value, Edit details, Sell or dispose… (record the proceeds first; a preview, the write-off warning, then Confirm and close); loans secured with Unlink and "Link a loan…"; the Equity card with its figures, chart and Built from | The same (`property.rs`, L92): Record value… is the page's main action (`r`); the dispose sheet previews, then its destructive Close asset button closes; the Equity card's chart is the chart kit's (`charts::equity`) with a day card; Built from is a table with its total row |
| Balance summary band: Purser balance with its card, credit remaining or over the limit, the pill (N not cleared · $X → Not cleared; Same; Difference; not compared), the online balance with its card, "as of" and the stale age, "The bank sent no balance to compare" | The same words, on one line (L86); each card is the figure's tooltip and part of its accessible name; the not-cleared pill is a button that opens Not cleared |
| Balance and forecast card, a day opening the register on that day (Upcoming for a day ahead); its legend (Balance or Amount owed, Forecast · N scheduled or No scheduled transactions, Estimate range) and Could dip as its own warning line, each explaining itself on hover and focus; "Click to see it in the register" in the day card (purser#1490) | The chart kit (§9), the short chart: its figures in a column beside the plot where the page is 760 px wide or more, above it otherwise (L86); the dates are set to the day, with "Showing ⟨day⟩" and "Show all days"; the card folds (L55); the legend and the Could dip line as on the web, their hints shown while focused (L57) |
| "Upcoming and estimate details" (a disclosure under the legend): each upcoming event's date, name and amount, its amount calculation and certainty; Update evidence (dimension, certainty, source, as of, evidence) | A disclosure at the end of the legend's line that opens in place (its list scrolls past 20 rem); Update evidence… opens the side sheet over the page: Dimension and Certainty as segments, Source in words, As of a date field starting on today, Evidence; the web's note in its footer (L86) |
| Views: All activity, Not cleared (its count), Upcoming, with their hints | Tabs with the same words and hints; the chosen one is drawn chosen and announced pressed (L73) |
| Search with "?" syntax help; "Did you mean …?" | The search field (`/`), the "?" button listing the web's examples; the suggestion is a button |
| Status: All, Pending, Posted (All activity) | A segmented control |
| Start and end dates | One "Any date" control (`kit::filters::DateRange`, L86): presets (This month, Last month, Last 30 days, This year, Last year) and two date fields (`kit::date_field`, L78); the button names the range in words |
| Needs review with its count; Show voided | Toggle chips with the same words and help |
| Merge… while a split entry waits for this account's bank row (`/merges?account=`, or a waiting entry on the page) | The same button at the filter row's end, only then (L86) |
| Add transaction's form: date, payee, memo (purser#1487), category or account, direction, amount, its help line, Save, Cancel, "Saved. …" | The side sheet over the page's right side, "Add transaction · ⟨account⟩" (`n`; L77): labelled fields Date (a date field), Payee, Category or account, Amount with Money out / Money in, Memo; the help line in its footer; Ctrl+Enter saves, Esc cancels and the focus goes back where it was; the same words. The payee completes from the ledger's payees, here and in both edit forms, and here it fills the category (L125) |
| Columns: cleared mark, date, payee (a transfer by its other account; a scheduled row's calendar icon before it, purser#1485; the second line: the person's memo, purser#1487), category (picker), amount, balance, History, More actions | The same columns, with History in the row's menu only (L78); the calendar icon's explainer shows on hover and under it while the icon itself holds the focus (it is a tab stop; selecting the row does not show it, L71), a click on it or the menu's "Open schedule" opens the schedule (L61); the mark's words are its tooltip and spoken; the category cell is a button that opens the picker (also "Change category…" in the menu) |
| The headers ✓ (Cleared), Date, Payee, Category and Amount sort (purser#1589): a click sorts, a second reverses | The same (`kit::sort_head`, L132), read from the server a page at a time by offset. Balance keeps its column and is empty under any order but date |
| A split's category: its main line "+N" (or "Split from ⟨account⟩"), the split card (decision 210) on hover and focus, "Click to edit the lines" | The same button and card; the card opens on hover and while the row has the keyboard focus, and the row's spoken name carries it (L44, L51) |
| Row tags (Void/VOID, Expected, Needs review with its reason, a split entry's state); how a row got its category and who linked a transfer are in its History, not tags (purser#1484) | The same tags and words, spoken with the row; History shows the server's words (L60) |
| Recommended split, Recommended transfer and Recommended match in the Category cell, each previewing what accepting it does on hover and focus (purser#1486); decisions: Link transfer…, Not a transfer, Match, Not this one, Accept…, Send to AI for categorization | The same chips, previews and words; a preview opens on hover and while the row holds the keyboard focus, and the row's spoken name carries it; a match's shows the row as it will be recorded, the difference placed (L119), and none ends with a footer (L118); the decisions are buttons after the chips; where they do not all fit, the chip's words are cut and the decisions stay whole, a check mark and a cross where even they do not fit (L111); Link transfer and Accept open the side sheet (L47); the recommended split's chip and the menu's "Recommended split…" open its card on Needs attention (L62) |
| "Changed from X · Undo" after recategorizing a posted row; the AI's answer | The same, in the category cell |
| "Marked as a securities trade. A rule for rows like this one is waiting in Needs attention." | The same words; Needs attention is a button to the app's own page |
| More actions: Ask ⟨agent⟩ about this, Have ⟨agent⟩ change this, then Edit, Find transfer, Find transfer… (a one-sided bank row with no recommended transfer, purser#1491), Post, Split…, Confirm category, Recategorize with AI, Void…, Restore, Unlink transfer, Enter, Override, Mark paid, Skip, Delete | The row's menu (`kit::menu`, L78: Enter, the ⋯ button, a right-click, the Menu key or Shift+F10), under its row or above it where there is no room, each item with its key: the agent's items first, then History, Change category…, the row's actions, Copy, and the destructive ones after a separator; Unlink, Skip and Delete ask first in a dialog that starts on Cancel and whose button names the action (`kit::dialog`, L79) |
| Panels under a row: edit, override, void (an optional note; the row then says "Voided", its note in the tooltip, L120), accept (note), split editor, Mark paid (no feed: Paid; else the bank row, for a transfer the row of whichever account has the feed), Find transfer, Link transfer ("Link these automatically from now on") | The side sheet over the page's right side (L47): labelled fields, Mark paid by the feeds of both accounts (L129), a date as the date field (L78, L86), Ctrl+Enter saves, Esc closes; a failure reads as a sentence (L81). The split editor's Remove the split asks first in the web's words, in place, starting on Keep split; Esc keeps it (L72) |
| History (who made the row, how and when, its text from where it came: "Bank text", "Imported text" or "Text entered", purser#1487; the changes since) | The menu's History item; the side sheet; the same words (L64) |
| Not cleared's note and its total | The same words |
| The empty list: "Nothing is waiting for the bank on this account.", "Nothing is planned on this account.", "No transactions match." | The same words; All activity with no filter says "No transactions yet. Connect a bank feed or import a file to see them here." (the Overview's words for no transactions), so "No transactions match." is only for a filter (L72) |
| Paging: "Showing 1 to 50 of N transactions", Previous, Next | One list as long as the read (L46); the footer says "Showing 1–200 of 50,000 transactions" for the 200-row page the focused row is on; Previous and Next move a page |

The register offers reviewed posted corrections and undo, transfer partners,
recommended split review, backing rows, merge and unmerge, and asset reversals.
History links to audit requests when the response permits it. Confirming a
reconciliation applies only through the statement date.

### The Accounts list (issue #12)

The web app's Accounts page, row for row, as the kit's table (§17.4): each account with its icon
(which names its type on hover), name, hidden and closed badges and ledger path; Synced through
(the feed's provider, or "Entered by hand") and Last synced for a connected account, the web's
columns in place of a Type column (L76); and its balance in its own currency; the sidebar's
groups (Banking, Credit cards, Investments, Property, Loans, Other) with their counts and exact
decimal subtotals ("Mixed currencies" when a group mixes them); under Investments, when its
accounts span more than one group, the sub-groups Brokerage, Retirement and Other with their
subtotals (server #1343, decisions 321 and 336); Show hidden and Show closed; Sync now when a
connection that is not removed exists. The page subscribes to its read on `/live`, so a balance
changes in place and glows with its old value struck through (§4). The sidebar's groups come from
the same grouping, so Investments shows the same sub-headings with their subtotals there (as the
web sidebar does). In both, a group's (or sub-group's) favorites come first, by name whatever the
case, then the rest in the server's order, with a small filled star before each favorite's name
that a screen reader hears as "Favorite, " (server #1580, decision 428; `accounts::favorites_first`,
L123). Linux-specific: L29–L31.

### Bills & income (issue #11)

The web page (`Schedules.tsx`, `schedules/ScheduleForm.tsx`, `ScheduleLines.tsx`) control for
control, as one Linux page (L35):

| Web control | Linux |
|---|---|
| Show status (Active, Paused, Ended, All) | The header's Show status choice |
| Detect now; its "Detection found …" notice | Header button and the palette's "Detect now" |
| New scheduled transaction | Header button, `n`, the palette |
| "N suggestions await a decision on the Needs attention page" | The same words; Needs attention opens the app's own page |
| One card per account, "N scheduled · next due …", View forecast → | The same; View forecast opens the account's page in the app with its 30-day forecast on and the chart shown (the web's `?forecast=30`, L73) |
| Table: payee or account, category, repeats, amount (estimate "≈", "pays balance", "from history", its basis on hover), next due, status | The same columns and words (`bills::rows`, ported from the web helpers); the name starts at its column's left edge, and on a narrow page the name column gives way with the other columns of words, not alone, while the amount and next due stay whole (L73); the status is a state pill, a category cut short has its whole name as a tooltip (L101) |
| The row's name opens the form; the row's ⋯ menu ("More actions for ⟨name⟩"): Show occurrences / Hide occurrences, Edit…, Pause / Resume, End… with "End X? This is permanent; history stays." (decision 418) | The same name and menu (L59): the ⋯ button at the row's end or Enter on the row opens it; `o` and `e` stay; an ended row's menu has only its occurrences; Pause or resume and End also from the palette; End asks in a dialog that starts on Cancel |
| Occurrences: due, slot, amount, Entered / overdue, basis badge, certainty (a disclosure of its details), "Waiting for review of the proposed match." | The same, as rows in the page's list (j/k reach them; each is an agent anchor); the certainty is a button on the row that shows or hides its details (L59); an occurrence is named as its schedule's row (L128) |
| Occurrence actions, an expected occurrence's ⋯ menu: Enter, Override… (amount, date), Statement… (balance as printed, closing date, minimum due) on a card payment, Reset on an override, Skip; Update evidence (dimension, certainty, source, as of, evidence, value) | The occurrence's ⋯ menu (the button or Enter on it, L59): Enter, Override…, Statement…, Reset, Update evidence… / Hide evidence, Skip; the same fields, in a form under the occurrence with the focus in it; Save, Cancel or Esc give the focus back to the occurrence |
| Recently matched occurrences (N, up to 50) | A disclosure button with the same words; each occurrence's certainty is the same disclosure as an upcoming one's, its original estimate beside the actual (L101) |
| The form, three groups with everything in view (purser#1622): **What it is** (account, category or transfer to, payee, memo, the amount's kind, estimate basis, card payment, later payments, statements to average, the amount, the split), **When it happens** (the schedule in words, repeats and its day, weekday, month or rule, starts from, ends, date certainty, enter automatically) and **How Purser matches it to a transaction** (the Bank text, Amount and Date criteria, then the account's recent bank transactions, each "matches" or what differs) | The same groups, labels and words, in a side sheet over the page's right side, titled as the row it is opened from (L128; `bills::form` holds the logic, `pages::bills::sheet` draws it, L133). Fields stand side by side where they fit. The preview is the kit's table, a Tab stop of its own. Starts from (On) and Last date are date fields (L78); the shared sheet (`kit::sheet`, L77) keeps Create or Save and Cancel in its footer in the desktop's order (§17.5), with one hint for the first thing missing; Ctrl+Enter saves, Esc cancels. The payee completes from the ledger's payees (L125) |
| The page reads live (row glow, previous values, the agent's name) | `/live` subscriptions for every read the page shows (§4); `bills::glow` |

Nothing on the web page is left out of the beta. The web's `?edit=<schedule>` link is the
route `EditSchedule { id }` (Needs attention's "Edit schedule" on a late bill): the page lists
every status, focuses that schedule's row and opens its form once; an ended or unlisted
schedule opens nothing, as on the web (L35). The web's `?schedule=&occurrence=` link (an
occurrence opened in its schedule's panel) has no route yet: nothing in the app links to one.

### The Overview (issue #9)

The web page (`pages/Dashboard.tsx` and `pages/overview/`) part for part, in its order, as one
Linux page (`pages/overview.rs`; its reads and words in `overview/`). Every figure is a read's:
the charts' through the chart kit (§9), the rest as the server sent it (L42–L44).

| Web control | Linux |
|---|---|
| Header: the ledger day ("Sunday, December 13, 2026") | The page header (L80): Back and Forward, the title, the ledger day from the net worth read |
| "Bank feed synced 2 minutes ago" / "Bank feed not synced yet", its exact time on hover, linking to Settings → Connections | The same words and hover, a link to Settings › Connections among the header's facts |
| Sync now (every connection; members too), its result line | The same button and line, shared with the Accounts list (`pages/sync_now.rs`); the palette's "Sync now" |
| Net worth card: today's figure, the change over the window, the window switch (only the windows covered), the chart, Assets and Liabilities | The chart kit's Net worth chart (its tiles, ranges, day cards and keys, L36) |
| Including unvested, Assets including unvested, Valuation incomplete, Stale prices, the Unvested stock disclosure and its details | The same lines from `GET /networth/potential`, at the foot of the Net worth card (L82); the disclosure is a button |
| Needs attention card: the counted levels, a tab per problem or decide type and one for Recommendations, the tab's help line and first three items with every button, See all N, Review N, Done for you · N … See it / See them, Retry attention checks, a type's Retry | The same, drawn by the Needs attention page's own cards (L42); the links open the app's Needs attention page on their type |
| Spending in {month}: total, budget line (exactly one active budget), the five largest categories and Everything else, Income / Spending / Left over | The chart kit's Spending chart (its bars and tiles) titled "Spending in {month}", the budget line under its tiles |
| Spending report (link) | View spending and Budgets |
| Coming up: the soonest expected rows of the next 30 days (date, name, account, amount, ≈ for an estimate), each linking to its account's register; "Nothing expected …"; a planned row is asked about as its schedule's occurrence | The same rows; Enter or a click opens the account's register with that row selected and in view (L80); a planned row's agent anchor carries its occurrence's date (L44) |
| Coming up's forecast line per checking account (up to two): "… falls below … on …, lowest … on …" or "… stays above … for the next 30 days.", linking to the account's forecast | The same words from each account's balance chart read (forecast alone, 30 days); an entry of the list that opens the account's page |
| Bills & income (link) | A button: the app's Bills & income |
| Recent transactions: date, payee (transfer named "Transfer to/from …" with its second line), category (split's main line +N with the split card on hover; Needs review), account, amount, Pending; the row's pin | The same columns and badges, Pending beside the payee and the category beside it (L82); the split card on hover and keyboard focus (L44, L51); the pin is its icon and opens its agent request; Enter or a click opens the account's register at that row, selected (L80) |
| All transactions (link) | All transactions opens the cross-account list |
| Live rows (glow, previous values, the agent's name) | `/live` subscriptions for every list read (§4) |
| First-run checklist and New bank accounts (administrators) | The same cards in the web's words: each open step with its reason, its link and Dismiss (remembered on this computer); each waiting bank account with Map or ignore (L82) |
| The Accounts card below the large breakpoint | Not shown: the sidebar always lists the accounts (L43) |

### Search every account (issue #37)

Search and Transactions use the same cross-account read. Search keeps a
dedicated query field and results list. Transactions also opens without a query.

| Web control (`pages/Transactions.tsx`, the sidebar's search) | Linux |
|---|---|
| The sidebar's "Search every account" field | The same field; Enter opens the Search page with its results. `/` reaches it on any page without a search of its own; the palette's "Search…" opens the page with its field focused |
| "Search transactions" field, typed text searched once typing pauses (250 ms), with the "?" syntax help | The page's field, the same pause, the same "?" list (the register's) |
| "No transactions match." and "Did you mean …?" | The same words; the suggestion is a button |
| The read: `GET /transactions` without an account, All activity's statuses, `with_category_provenance`, `q`, `limit`, `offset` | The same read, a page of 200 at a time as rows come into view (L46's window); live on `/live` like the register (§4) |
| The rows: the register's table with an Account column in place of the balance; a transfer under its outgoing account, as money out (`acrossAccountsRow`) | The register's row cells (`pages/register_row.rs`, `register::rows::view`): date, payee or "Transfer to …" with its second line and tags, category with its provenance, amount, account; spoken payee, amount, date, cleared state, then "in ⟨account⟩", the category and the tags |
| The account name links to its register | Search: Enter or a click on the row opens its account's register at that transaction, selected (L50). Transactions: the account's name is a link that does so (L87) |
| "Showing 1 to 50 of N transactions", Previous, Next | "Showing 1–200 of N transactions" for the focused row's page, Previous and Next (as the register, L46) |
| "Every account, newest first." | The same words in that order; "Every account." while the list is sorted another way (as the web) |
| The headers Date, Payee, Category and Amount sort (purser#1589) | The same (`kit::sort_head`, L132), on Search and on Transactions; Account is not a column the server sorts by |
| Account, posting-account, Category, Status, Start and End date filters; Needs review with its count; the payee filter tag | Transactions' one filter row (L87): the Account choice, the posting-account filter (`kit::filters::AccountsFilter`) while one is applied, as the web's "Account filters" popover, Category and Status choices, one "Any date" control with presets (`kit::filters::DateRange`), Needs review as a toggle chip, the payee as a removable chip, Clear filters while any is set |
| The row's editing: category picker, decisions, More actions, History; Add transaction | Transactions acts as the register (L87): the category cell is a quiet button whose picker writes the pick at once, a recommendation's decisions are buttons on the row, and Enter, a double click, ⋯, a right-click, the Menu key or Shift+F10 open the register's own row menu, whose sheets, questions and writes are the register's, over this page. Add transaction (`n`, the header's main action) opens the register's sheet with an Account field first and keeps the page and its filters |
| Selecting rows (the web's checkboxes) | Shift-click, Ctrl-click, Shift+J / Shift+K and Space; a bar above the list then says how many and offers Change category… (previewed, in the side sheet), Inspect or ask the agent (Selected transactions: the rows as a table, date, payee, category, amount, account and the AI's answer once asked, with Send to AI for categorization as the page's main action; Enter opens a row in its register), Copy (Ctrl+C) and Clear selection (L87). Beside the count is what the rows add up to, and Select All takes every row the filters match, to add them up (L126) |
| Every transaction without a query (the Transactions page) | Transactions |

## 6. Interaction: keyboard first, mouse fully supported

Owner: "Being keyboard friendly is a first design choice for linux. But we also support mouse."
Every action has a key and a pointer path.

| Key | Action |
|---|---|
| `/` | Search (register search on an account page, else "Search every account") |
| `j` / `k`, arrows | Move the focus between rows, items or chart days |
| `Enter` | Open the focused item (a register row or a Bills & income row: its menu, L47, L59); on a chart day, filter the register to that day |
| `a` | Ask {agent} about the focused item |
| `c` | Have {agent} change the focused item |
| `p` | Ask about this page |
| `Shift+j` / `Shift+k`, Shift-click | Add rows to the selection (up to 20, as on the web); Shift-click selects the range from the focused row, Ctrl-click adds or removes one row (L78) |
| `Ctrl+A` | On a register, Transactions and Search: select every transaction the filters match, to see what they add up to (L126) |
| `Menu`, `Shift+F10` | The focused row's menu, as its ⋯ button or a right-click (L78) |
| `Ctrl+C` | Copy the selected rows (or the focused one) as tab-separated text: date, payee, category, amount (L78) |
| `Ctrl+Enter` | Send (Ask popover, follow-up) |
| `Ctrl+K` | Command palette (the shared command list; the web gets it too, server #1334); its "Search…" opens Search every account (L50) |
| `Ctrl+.` | Show or hide the agent panel |
| `n` | Add transaction / New scheduled transaction on pages that have one |
| `o` | Bills & income: show or hide the focused scheduled transaction's occurrences (L35) |
| `e` | Edit the focused item (Bills & income: the scheduled transaction's form, L35; a register row that offers Edit: its form) |
| `Esc` | Close the topmost popover, cancel pick mode, close the agent panel lying over the page (L55) |
| `?` | All keys |
| `1`–`9` | The focused item's buttons, in order (Needs attention and its card on the Overview, L33, L42) |
| `[` / `]` | On a balance forecast: the previous or next day with scheduled transactions (L49) |
| `g` | On an account page: show or hide the balance chart (L55) |
| `f` | On an account page: add the account to the favorites, or remove it (L122) |
| `r` | On a loan's or an asset's page: Record balance… or Record value… (L91, L92) |
| `→` / `←` | In a table whose rows open in place (Spending's categories): open the focused row, or step into it; close it, or go to its parent (L75) |
| `[` / `]` | On Spending: the period before or after this one (L75) |

Standard desktop keys complete the table (L17, §17.4): Alt+Left and Alt+Right (and the mouse's
side buttons) go Back and Forward, Ctrl+F searches as `/`, Ctrl+N adds as `n`, Ctrl+, opens
Settings, F1 lists all keys as `?`, Ctrl+Q quits (L80, L82), F2 renames the account on its page (L90). Tab and Shift+Tab move between the regions
(sidebar, agent bar, page, agent panel, status line) and their controls; Home, End, Page Up and
Page Down move in any list; the arrow keys resize the agent panel from its focused edge. A command
without a key of its own (go to a page, Sync now, Sign out, Sign in again) is reached from the keyboard through the
palette. The `?` list, the palette and the status line's hints are all built from the one command
registry (§16), so they cannot disagree with the keys. On a chart, ← and → step through its days
(or bars) as well, Page Up and Page Down move a week, Home and End go to its ends (L36).

The palette's command names are the shared list from server #1334 (pages, accounts, the agent
tools, Sync now, Add transaction, New scheduled transaction); until the server's DESIGN.md
"Clients" section publishes the list, #1334 is the source and the names live in one table here.
Go to lists the pages, Accounts, "Search…" and the accounts first, then what can be done from
there (Add account…, Back), and Settings' own sections last (L112).

- **The focused item replaces pick mode.** Whatever row, figure or chart has focus is the anchor
  for Ask and Have it change. Clicking an Ask button with nothing focused enters pick mode exactly
  as on the web. Pick mode ends with the next item the person opens (Enter or a click), which
  becomes the anchor, or with Esc (L18). A row the person clicked has the focus, so the agent bar's
  Ask then asks about it.
- **The agent panel** is a docked, resizable right column, open across pages. Where docking it
  would leave the register narrower than its narrowest complete row (the compact row: no balance
  or History), it lies over the page instead, sliding in from the right below the agent bar; the
  page keeps its full width under it, and Esc, `Ctrl+.` or the agent bar's Hide panel closes it
  (L55).
- **The status line** at the bottom: on a register, how many rows are selected and what they
  add up to, while any are (L126); live state, the server and its certificate trust, the bank
  feeds, agent presence, and key hints for the current view, each part only while it is true and
  fits whole; the server, the feeds and the agent are buttons to their pages (L81). The
  signed-in person is named at the sidebar's foot, on one row that opens the account menu:
  Your account, About Purser, Sign out (L81 amends L45; L131).

## 7. Appearance follows the desktop

Owner: "esp on omarchy I want to support the user's desktop theme."

Theme source, first that applies:

1. **Omarchy**: `~/.local/state/omarchy/current/theme/colors.toml`, watched for changes so a theme
   switch applies live. `omarchy-theme-set` replaces the whole theme directory, so the app watches
   the path (its identity and modification time), not the file it first opened. Omarchy's
   monospace font (`fc-match monospace`) for the whole UI (the terminal look).
2. **Any desktop with the XDG Settings portal** (GNOME, KDE Plasma, COSMIC, others): light or dark
   from `org.freedesktop.appearance color-scheme`, the accent from `accent-color`, the system UI
   font; live on change. Portals differ in what they serve: GNOME's serves the accent the person
   chose; KDE's serves the colour scheme's selection colour (the accent as the scheme tints it);
   the GTK portal used on wlroots desktops serves the colour scheme but no accent, and then the
   app keeps Purser's own accent.
3. **Fallback**: Purser's own light and dark themes, the web app's tokens (its `index.css` OKLCH
   values in sRGB: surface = background, sidebar and raised = card, status line = muted, selected
   row = primary at 10% over card); light or dark as the window appearance says.

The UI font outside Omarchy is the portal's `org.gnome.desktop.interface font-name` (GNOME),
else Plasma's `kdeglobals` `[General] font`, else fontconfig's `sans-serif`; every family is
resolved through `fc-match`, so the app never asks for a font that is not installed. A path, a
code or an example search is in fontconfig's `monospace`, resolved the same way
(`fonts::monospace`). Reduced
motion comes from the portal's `reduced-motion`. A column that shows a date or an amount is
measured in that font and size, so a wide font (Omarchy's monospace) keeps them on one line; a
column of words ends in an ellipsis (L52).

Purser's semantic tokens map onto Omarchy's palette keys:

| Purser token | Omarchy key |
|---|---|
| surface | `background` |
| sidebar | `dark_background` |
| status line | `darker_background` |
| raised (tiles, popovers) | `lighter_background` |
| selected row | `selection` |
| text | `bright_foreground` |
| secondary text | `foreground`, lightened toward `bright_foreground` until it reaches 4.5:1 |
| border | `muted` |
| accent, primary button | `accent` |
| money in, success | `green` |
| negative, destructive | `red` |
| warning, pending | `yellow` |
| agent | `bright_magenta` (owner agreed: the agent takes the theme's magenta) |

Every pairing is checked for contrast at load (text 4.5:1, large text and lines 3:1); a theme pair
that fails is adjusted toward the foreground, never shown failing.

## 8. Window chrome

- Tiling compositors (Hyprland/Omarchy, Sway, others with no decorations): no title bar.
- GNOME and others that expect client-side decorations: the app draws a header bar with the page
  title and window buttons.
- KDE Plasma and others that offer server-side decorations (`xdg-decoration`): the desktop's frame.
- How it decides: the app asks for server-side decorations. If the compositor agrees, or the
  window is tiled on all four sides, the app draws no title bar; otherwise it draws the header
  bar, with real, named window buttons for the controls the desktop offers (on GNOME, Close only
  by default), a shadow, rounded corners and resize edges in the shadow (the window's client
  inset), as GNOME's own apps have.

## 9. Charts

Owner: "make sure that charting ... is going to be done consistently ... Data and insights on the
graph must be consistent, but user experience can differ based on native experience."

- **Every figure comes from the server.** Charts draw the server's chart reads (#1333): points,
  forecast, estimate range, markers, alerts and tile values. The app never computes a chart figure.
- **One chart kit.** All charts live in one `charts` module built on `gpui-component`'s `plot`
  layer (scales, axes, shapes, tooltips); where that layer falls short, the same module draws with
  GPUI paths. No view draws a chart outside it. Not the high-level `LineChart`/`AreaChart`: they
  cannot draw the dashed forecast after today, the estimate band, the minimum-balance line or
  chosen markers.
- **Rules every chart follows:** history in the accent colour; forecast dashed; estimate range
  shaded; minimum balance or credit limit line in the warning colour; negative values red; a value
  axis and a legend naming each line and mark (L83); the same hover card layout; arrow keys step
  through days and Enter filters the register to that day; the pointer gives the same results; a
  chart with nothing to draw says why in the web's sentence.
- **Accessible:** each chart exposes a one-line summary to assistive technology (for example
  "Balance, past 3 months, lowest $1,823.56 on Dec 18, forecast") and lets a screen reader step
  through its points.
- Beta charts: account balance and forecast, net worth, spending by category. The kit also draws
  budget against actual (server read `GET /budgets/{id}/charts/actual`) for the Budgets page.

How the kit builds these rules (issue #6, `app/src/charts/`):

- **Reads.** `GET /accounts/{id}/charts/balance` (`history`, `forecast`), `GET /charts/net-worth`
  (`range`), `GET /charts/spending` (`start`, `end`, `limit`, `previous_start`, `previous_end`)
  and `GET /budgets/{id}/charts/actual` (`period`). Money stays a decimal string and becomes a
  `rust_decimal` only on the plot's scale, as a pixel position. A forecast that answers 503
  `forecast_updating` is asked again after its `Retry-After`, as on the web; a failed forecast
  draws the history alone with "Could not load the forecast: …"; a failed range switch keeps the
  chart on screen with the error, and a switch dims the chart until its answer arrives.
- **What a chart says** (the summary, the tiles, the alerts, the Balance legend and Could dip line
  (purser#1490, L57) and the hover card) is built only from
  the read's fields; the words are the app's (the web app's range names, "Lowest" / "Most owed",
  the alert sentences of server decision 334, "<1%"). A test checks that every amount and
  percent the kit shows is one the read sent.
- **Drawing.** The plot layer's scales, axis labels, grid lines, area and tooltip; GPUI paths for
  the dashed, stepped forecast (joined at Today's balance), the estimate band and the part of a
  line below zero (red). The date axis ticks months as the web app does. The value axis (L83,
  `charts::axis`): a faint line at the highest and the lowest value the plot draws (the read's own
  values, labelled in short form, "$18.7k" and "$14.6k", as the web's `formatMoneyCompact`) and one
  fainter line at the roundest value between them with room (1, 2 or 5 times a power of ten,
  "$16k"), the plot keeping 8% headroom above and below as the web's; labels sit at the left over
  the card's colour, and one that would touch a reference line's label is left out. Spending
  bars use one money scale for every bar; budget bars measure each line against its own budget,
  on one scale for every bar (the furthest a bar runs past its budget, at most half again), as
  the web's `chartBars` (the geometry is the app's, server decision 335). Colours: history and
  bars in the accent; reference lines and the even-pace tick in the warning colour; over budget
  and below zero in the negative colour; a brokerage account's "Starting value plus money added"
  dashed in the secondary text colour; one colour per asset class (US stocks in the accent, each
  other class the accent's hue turned by a fixed seventh of the circle, cash secondary,
  Unclassified the border colour); everything from the theme tokens (§7).
- **One hover card.** The pointer's card and the keyboard's card are the same `Card` (title, then
  rows with a series swatch): the pointer shows it while hovering; the focused day shows it while
  the chart has the focus. Today is two points on the Balance chart (today's balance, then the
  forecast's day 0 after what is due today); the pointer and the keyboard both take the later.
- **Keys and pointer** (L36). The plot is a list of days or bars: ← →, j k, ↑ ↓, Home, End,
  Page Up and Page Down move; Enter opens the focused day, a click opens the day under the
  pointer. Opening a Balance chart day filters the account's register to that day ("Showing
  Dec 18, 2026", with "Show all days"); the page decides what a day or a bar opens elsewhere.
- **Screen readers.** The plot is a list box named by the chart's one-line summary ("Balance, past
  3 months -$202.88 (-4.93%), forecast next 30 days, lowest $1,819.16 on Dec 18, 2026, forecast.
  Falls below your $2,000.00 minimum on Dec 18, 2026."); the focused day is its active item,
  read as its card, with its position ("3 of 122").
- **Agent.** The focused day (or bar) is the anchor for Ask and Have it change (L5), as
  "Balance: Dec 18, 2026, forecast, Balance $1,819.16, …".
- **Scheduled days** (issue #36, server decision 379, L49). A chart that marks scheduled days
  (the Balance chart with its forecast; the Overview draws none) reads each forecast event's
  `payee`, `schedule_id` and `occurrence_date`. Its card names each occurrence by its payee (its
  description where it has none, as for a transfer, and under the payee when the two differ),
  with the signed amount as the register shows it; the focused day's spoken name is the same
  card. The pointer snaps to a scheduled day within 12 px (the later on a tie), elsewhere the
  nearest day; a row under the date axis marks every scheduled day (its target is the snap, 24 px
  wide; the active one grows), the plot growing by the row's 18 px. The forecast line itself has
  no mark at a scheduled day, at any window (L117). The guide line runs from above the plot through the row and the active point
  grows to 12 px. A click or Enter on a day with a card (scheduled transactions, or the lowest
  point) pins it: the card stays while the pointer moves, leaves or the chart loses the focus,
  with a solid guide line; Esc, a press anywhere else or a range switch lets go; a click on
  another day with a card moves the pin, a click on a day without one opens that day and lets
  go. Pinning still opens the day (the register filters to it). `[` and `]` go to the previous
  or next scheduled day (from the focused day; at either end they stay). The summary ends
  "Press [ and ] to jump between scheduled days, Enter to keep a day's card open." when there
  are any. Every other chart behaves as before.
- **Ranges.** The Balance and Net worth charts offer the history windows the read says the
  history covers (none when one); the Balance chart offers the forecast lengths Off, 30d, 90d, 1Y.
  The account page opens at the web app's per-type defaults (checking, savings, cash and credit
  cards at 3 months and 30 days; any other type at a year without a forecast).
- **Brokerage accounts** (#1344). A brokerage account's Balance read carries `put_in` and `gain`
  per day and the window's `gain`: the chart draws the "Starting value plus money added" line
  under the value, its legend reads Value and Starting value plus money added (the latter
  explaining itself as the web's key), a day's card reads Value, Starting value plus money added
  and Gain, and while no forecast follows the history a bracket at the right edge labels the
  gain in whole units ("+$3,629 gain", green up, red down).
- **Budget against actual** (L85). Under each group's heading (the read's: Spending, Income,
  Yearly lines, year to date) a line's name and "$106 of $75" (whole units, red when over) sit
  over its bar: the budget's track, the actual, what is scheduled to come, where the budget ends
  on a bar that runs past it, and the even-pace tick. The legend keys only what the bars draw, in
  the web's words. A bar is one piece (`draw::budget_marks`, `draw::budget_bar`) that the chart
  paints and a table cell can lay out, so a budget table can draw the same bars.
- **Investment charts** (L84, `charts::investments`): value, growth, gain, price and the asset
  mix over time, each with the value axis, a legend naming each line drawn and the same keys,
  pointer and day card as the Balance chart; the plot is a list box named by its summary
  ("Growth, Dec 25, 2025 to Dec 24, 2026, 23.78% on Dec 24, 2026"), its focused day the active
  item. Returns read with two decimals. The mix over time is one stacked chart (L98): each
  class's band from the server's `bar_share`, bottom up in the web's class order, 0% to 100%,
  the legend's keys boxes and the day card each class's value and share.
- **Placement.** The account page shows the Balance chart between the summary band and the
  register (issue #7), as the shorter chart (`ChartView::set_compact`, L85: 170 px of plot and
  the row of scheduled days, its tiles on one line); the Overview (issue #9) shows Net worth and Spending in {month} (the
  month to the server's ledger day, which the net worth read carries, the five largest
  categories, as the web card asks), and Coming up's forecast lines come from each checking
  account's Balance read with the forecast alone.
- **Loan payoff and equity** (L91, L92, `charts::payoff`, `charts::equity`): a loan's page draws
  the payoff read's curves (recorded, your schedule, required payments, a what-if, the original
  schedule) for the balance and the interest paid, dashed as the web's, with Today, the value
  axis, a two-row legend (Balance, Interest) and the day card (up to today what was recorded and
  the original schedule; after it every projection, each balance with its interest). A
  property's page draws the equity read: what is owed and the equity above it as bands, lighter
  after today, with its legend and a day card of the value and what is owed. Both are lists of
  their sampled days (← →, Page Up and Down a year, Home, End).

## 10. Accessibility

- GPUI's accessibility tree reaches AT-SPI; Orca is the reference screen reader.
- On a page with several lists (the Overview's charts, Needs attention, Coming up and Recent
  transactions) only the list that has the focus announces a selected row: Orca follows a list that
  appears with a selected row, which would pull it away from the row the person is on (L112).
- **Gate (spike):** Orca reads a register row (payee, amount, date, cleared state) and the agent
  panel's answer. If that cannot be made to work, the client moves to Qt 6 / Qt Quick (owner agreed
  2026-12-13); the server designs do not change.
- Real controls with names for every icon-only button; focus is always visible; reduced motion is
  honoured.

## 11. Testing: everything in a sandbox

Owner: "I want everything to be sandbox tested versus me running the app on different
configurations and desktops. This can be a test suite that we run before a release."

- **Test server:** Postgres + Purser with synthetic data at user scale + a stand-in OIDC provider,
  in containers. Until server #1330 (OAuth) and #1332 (Purser's CA) land, an HTTPS stub in
  front of Purser answers discovery, the authorize page (checking the password with Purser) and
  the token exchange, on a certificate from a throwaway CA the app pins.
- **Desktop containers, headless:** Omarchy-style (Arch, Hyprland, Omarchy theme files), KDE Plasma,
  GNOME, and Sway for wlroots desktops; virtual outputs including fractional scaling; Mesa's software
  Vulkan where no GPU is present.
- **Driving and checking:** through the accessibility tree (AT-SPI), which also proves screen-reader
  reach; Orca speech captured to a log and checked; screenshots compared with approved references
  per desktop and theme; the browser step of sign-in scripted against the test server (password and
  OIDC).
- **Performance:** a 50,000-row register scroll with frame timing, on a runner with a real GPU
  passed through to the container.
- **Shipped artifact:** the suite runs the Flatpak build, not only the raw binary; an arm64 smoke run
  (launch, sign in, screenshots) covers aarch64.
- **The Bills & income check (issue #11):** against the test server through the stub (which also
  proxies PATCH): create a schedule in the form's sheet (typed; on KDE, where the suite cannot
  type, the stub makes it), edit it, pause it (it leaves Active), Show status All, resume it, its
  occurrences (Skip, Override, Reset, Enter), a change made elsewhere by the agent's claimed
  request glowing within a second with the agent's name, and End after its confirmation (Cancel
  first), each action chosen from its row's ⋯ menu (L59); the ended row's menu offers only its
  occurrences. Its cleanup ends the schedule and voids what it entered. The same paths run in-process
  on synthetic data (`app/tests/bills.rs`).
- **The shell's checks (issue #3):** the command palette (the pages, Accounts and
  "Search…" in view as it opens, an account found by its name, choosing, Esc and Close),
  a keyboard-only walkthrough and a pointer walkthrough (every command's pointer path, through the
  accessibility tree's click actions), with screenshots of the palette and the key list; the
  theme check's screenshots give each desktop light and dark (two Omarchy themes on Hyprland).
  The suite checks the app's state through its event report (`PURSER_REPORT`), not through words
  on screen. The same walkthroughs run in-process on GPUI's test platform with `cargo test`
  (`app/tests/shell.rs`).
- **The agent integration's checks (issue #8):** a scripted agent (`checks/scripted_agent.py`)
  works the queue through the server's REST routes with the seeded API token. Each desktop starts
  with no agent requests and the agent last heard from ten minutes ago (the suite empties the
  throwaway database's request tables and moves its last contact back; the check puts the row it
  changed back when it ends), so a change request asked from two selected rows waits in the queue (the chip);
  the agent then renames a row's payee, which glows with the agent's name and its old payee, a
  Request done card appears and the row is pinned; a question is answered in the panel, and the
  Orca check reads that answer. Both run after the checks whose screenshots are approved
  references, since answers, times and cards differ from run to run. The same flows run in-process against the in-memory fake server
  (`app/tests/agent.rs`). The suite's stub proxies with the Purser session the person's sign-in
  opened, because only a person's sign-in may ask the agent.
- **The chart kit's checks (issue #6):** on the Overview and the account page, every amount the
  charts show (their summaries and focused days, read through the accessibility tree) is one the
  read sent; Orca reads the Balance chart's summary and its focused day, and the next day after
  →; Enter, and a click through the accessibility tree, open a day and filter the register to it;
  screenshots of both pages. The stub answers the chart reads with the app's synthetic reads
  (`app/src/charts/synthetic/`, the server's response schema), whichever server image runs, so
  the figures and the references are the same every day; the suite's charts therefore do not match
  the seeded register's balances. An error from the server's own chart read is passed on.
  In-process, `app/tests/charts.rs` walks the same keys and pointer paths on GPUI's test platform
  with `cargo test`. The balance projection (issue #36): `]` and `[` step between the scheduled
  days and Orca reads each day's card (its payee and description), Enter pins a scheduled day's
  card (`chart_pinned`) and Esc lets it go, where the suite can type; on Sway a virtual pointer
  (`checks/pointer.py`, wlr-virtual-pointer, added only while the check points) moves 8 px off a
  scheduled day towards a nearer one and reads the scheduled day (`chart_hover`), 13 px off the
  nearest, clicks a scheduled day to pin it, moves away with the card still pinned, and presses
  outside the plot to let it go. The stub's synthetic read carries decision 379's event fields
  (two schedules of one payee on one day, a transfer without a payee). In-process,
  `app/tests/charts.rs` covers snapping at 12 and 13 px on the line and in the row, every pin
  and unpin path, the keys and the card's words on every desktop's behalf.
- **The live check (issue #5):** against the test server's `/live` (the HTTPS stub serves it,
  following #1331's protocol, until the suite's Purser image has it: a write re-runs each distinct
  read it touches once, four at a time, and the 30-second tick only the reads that move with time,
  as the server's hub does and its `x-purser-live` topics say; the scripted agent writes past the
  stub, so its check asks the stub for the notice the server would send): a server-side write reaches
  the open register within a second of committing and glows, each timed write made once none of
  the app's requests has run on the server for a second (L53); a write by a claimed agent request
  carries the agent's name; a server restart reconnects with the last ETags (answered
  `unchanged`); `auth_required` is answered with a refreshed token on the same socket; a refused
  upgrade falls back to polling (the write arrives within 35 seconds) and the socket comes back;
  a revoked grant closes the socket (4401) and returns the app to sign-in. The stub's test
  controls (`/_suite/…`) take a key only the checks read; the check voids its writes at the end,
  so every desktop starts from the seeded rows. The stub's log times every request the app makes
  through it (`proxy`) and every read a subscription makes (`live_read`). The socket's protocol
  handling also runs in-process against a local stand-in server with `cargo test`
  (`app/tests/live_driver.rs`).
- **The Accounts list (issue #12):** from the sidebar's All accounts, the groups and subtotals
  read from the server and spoken ("Banking, 1 account, $…, expanded"), Show hidden reading
  again, a group header folding and unfolding, a server-side posted write changing the
  account's balance in place with a glow, and an account opening its page; a screenshot per
  desktop against its reference. The groups, sub-groups, subtotals and Sync now words also run
  in-process with `cargo test` (`app/tests/accounts.rs`, `app/tests/accounts_page.rs`).
- **The sidebar's groups (issue #51, L54):** the app restarted on its own synthetic accounts
  (the server's seed has one): several group headings, each after the first set off by a line,
  Credit cards' negative subtotal spoken; a screenshot per desktop against its reference, then
  the app restarted on the server. The spacing also runs in-process (`app/tests/shell.rs`).
- **The account page (issue #7):** after sign-in, against the seeded 50,000-row account: the
  first page alone is read (`register_loaded` with the whole total) and the footer says
  "Showing 1–200 of 49,993 transactions" (the seed's newest week is uncleared imports, which
  are `expected` rows: All activity leaves them out and Upcoming lists them, as on the web; the
  sign-in and frame-timing checks count All activity the same way); Not cleared, Pending, Needs review and back read
  again; Payee's and Amount's headers sort, say so and list the server's own sorted read, no row
  with a balance, and Date's returns to the usual order (as in Search; with a server that does not
  sort, the headers are plain); a row's menu starts with Ask and Have it change; its History opens in the side sheet
  with the history's lines; Add transaction opens and cancels; where the suite can type, `j`,
  Enter (the menu), Esc and `/` with a search, `Ctrl+A` with the count and total compared with
  the server's own answer, and a payee completed in Add transaction (announced as it is moved
  to, taken with Enter). The check writes nothing to the shared server.
  Every write (a category, Changed from · Undo, Add transaction, edit, void, delete with its
  question, split, the views and filters, paging by page) runs in-process on the synthetic
  stand-in (`app/tests/register.rs`), keyboard-only and pointer-only. The stub forwards PUT
  and DELETE (the split editor) as it does the other writes.
- **One scroll region (issue #50):** a fresh visit with no choice made starts with the chart
  folded (the suite's 1600×1000 outputs leave too little room for it and eight register rows);
  the title, the register's column heads and the footer stay in view and keep their bounds while
  the wheel over the register (Sway and Hyprland, through the virtual pointer) and the keys
  (`j`, Page Down, where the suite can type) move the register's rows; `g` shows the chart, the
  register giving it room, and folds it again; the header's Show chart and Hide chart (their
  click actions) do the same on every desktop; the choice is written and, after a restart, the
  chart shows though the window alone would fold it. The check ends with the chart hidden by
  choice; the chart check shows it for its own checks and hides it again. In-process, `app/tests/account_layout.rs` covers
  the same paths with the wheel, the threshold both ways, a remembered hidden choice and a window
  too short for the fixed parts (the parts above scroll; Add transaction, and the chart once
  shown or focused, come into view). The agent panel (L55): every suite window docks it beside
  the register's compact row, so after the restart it is open and docked, and the register is at
  least that row wide (`agent_panel_mode`'s `row`). On Sway a narrow floating window (1,000 px)
  leaves less: the panel closes as the window narrows (nothing chosen yet), the agent bar's Show
  panel opens it over the page (`overlay: true`), the register keeps its bounds under it, Esc
  closes it, and back in the tiling Show panel docks it again. The other desktops cannot narrow
  the window from the suite. In-process, the same test file finds the exact edge (docked with
  the register exactly its compact row wide, over the page a pixel narrower), the slide, the
  page's width under the panel, Esc, `Ctrl+.` and Hide panel closing it, and a docked panel that
  Esc leaves alone.
- **Needs attention (issue #10):** the stub seeds two late bills on the shared account: planned
  payments past their date with nothing recorded and "enter automatically" off, one one-time and
  one monthly. Both are made through the API; a new monthly schedule's first occurrence is the
  next one from today, so the stub moves it back in the suite's own database, as the suite seeds
  its other fixtures (the app reads it only through the API and `/live`). The check finds a
  heading for every type the server counts, cancels the one-time bill with the number keys
  (where the suite can type) and skips the monthly one through the buttons' click actions, sees
  each write answered 200 and the count drop in the page's summary and the sidebar's item, and
  opens the monthly bill's Edit schedule (its form on Bills & income, L35). Skipping what is
  left and ending both schedules voids every row they made, so the next desktop sees exactly
  the seeded rows. Every other type and decision runs
  in-process against the synthetic stand-in (`app/tests/attention_model.rs`,
  `app/tests/attention_page.rs`): the suite's server has no way to create suggestion cards, bank
  sign changes, feed logins or split entries on demand.
- **The Overview (issue #9):** every part's read lands; Recent transactions and Coming up list
  exactly the rows the server answers to the app's own reads (the check asks Purser the same
  paths with the seeded token), in their order, each with its date and the server's amount;
  Coming up's forecast line names the lowest point of the checking account's balance read; the
  Needs attention card has a tab (or its one heading) for every problem or decide type the
  summary counts; `a` on Coming up's first row asks about it (where the suite can type), and a
  click on a recent row (the accessibility tree's click) opens the account's page, the one
  account visit (each starts a 50,000-row register read); a screenshot. The parts'
  words, Tab order, number keys and links run in-process on synthetic data
  (`app/tests/overview_page.rs`); the palette check runs Bills & income's page command, since
  the Overview's Sync now needs a bank connection the suite's server does not have.
- **The split card (issue #39):** the stub seeds a manual pending row split into an income
  line and an expense line (split in place, so the rest of the ledger is untouched) and a
  one-time schedule whose occurrence was moved two days before its slot. On the Overview and
  in the register the row's accessible name carries the grouped card; keyboard focus opens the
  card (the app's `split_card` event), Orca reads it, Esc closes it (where the suite can
  type), and the pointer resting on the row's split cell opens it on Sway and Hyprland (a
  headless seat has no pointer: `checks/wl_pointer.py` adds a virtual one through the wlroots
  virtual pointer protocol while the check hovers); `a`
  on the moved occurrence in Coming up asks with its occurrence's date. The check runs after
  the checks that read the register's first rows and before the live check (which ends signed
  out), and its cleanup unsplits and voids the row,
  skips the occurrence and ends its schedule. Hover, Esc and the anchor also run in-process
  (`app/tests/register.rs`, `app/tests/overview_page.rs`).
- **Columns in the UI font (issue #49):** the stub seeds a manual pending row of today with a
  long income category ("Reimbursement from the extended household appliance service plan",
  made once on the shared server, since a category in use cannot be deleted) and +$123,456.78.
  In the register, with the agent panel open (a narrow list) and closed, and as a Search every
  account result, the row's cells as the app laid them out (its `row_cells` report: window
  bounds, and for the date and the amount their text shaped in the drawn font with its line
  height) show the date and the amount whole on one line, the category button inside its column
  and no cell running into the next. Hyprland's UI font is JetBrains Mono (Omarchy's monospace,
  set in the person's fontconfig as `omarchy-font-set` does); the other desktops check their
  own fonts. The cleanup voids the row. In-process, `app/tests/register.rs` and
  `app/tests/search.rs` assert the same under GPUI's test text system, which gives every
  character 0.6 em, as a monospace font does.
- **Presses out of view (issue #38):** a screen reader's or voice control's press on a control
  scrolled out of its region's view must reach it (§16). The suite makes the window short (250
  pixels of content) as a person does: GNOME's keyboard resize (Alt+F8 and the arrows), Sway's
  floating window; then, through the accessibility tree, it presses a control whose middle lies
  below where its scrolled region ends: All accounts below the sidebar's footer, the account below
  the Accounts list's toggles, a schedule's ⋯ button and its menu's Show occurrences (every
  status listed, so the Bills check's ended schedule is there) and the form's Enter automatically
  on Bills & income, the change request's thread
  and the Show what changed at its end in the agent panel, and, after the revoked check, Connect
  to a different server and Trust this server on the Connect screen. Each check records where the
  control and its region's end were, so a layout that brings the control into view fails it
  rather than passing untested; then the window gets its size back and the app its account page.
  Hyprland and KDE skip it: resizing a window there needs the compositor's own scripting.
- **Search every account (issue #37):** the palette's "Search…" (its entry's click action) opens
  the page; a search for a seeded payee lists exactly the rows Purser answers to the same read
  (the check asks with the seeded token), in its order, each spoken with its date, the server's
  amount and its account; Orca reads a result row (payee, amount, date, account); a click on a
  result (the accessibility tree's) opens its account's register at that row, selected
  (`row_revealed`); where the suite can type, Enter goes from the field to the results, Esc back
  to the field, and End then Enter opens the oldest result, which the register finds by its
  position in the 50,000-row account. Read-only. The same paths run in-process on synthetic data
  (`app/tests/search.rs`), whose dates are not in order, so there a deep row is found on its day
  (L50's fallback); `register::locate`'s unit tests walk the position path.
- **Instances:** each clone runs its own suite instance (container names, network and host port
  derived from the clone's path), so two runs on one machine never touch each other.
- **Connecting and signing in (issue #4):** links are opened through the desktop's
  `x-scheme-handler/purser` handler (`gio open`), as a person's browser opens them. The stub
  answers as #1330 and #1332 do (discovery with the issuer, the authorize redirect, Purser's
  sign-in page with a password or "Sign in with SSO" through a stand-in OIDC provider, the
  consent line, refresh rotation where a spent token revokes the grant, revocation) on two
  ports: Purser's own CA, and a "public" CA the desktops' system trust includes
  (`SSL_CERT_FILE`). gnome-keyring is the Secret Service on every desktop. Checks: the Connect
  screen and its refusals (plain http, a wrong fingerprint, system trust on Purser's CA), a
  system-trusted server by address, Purser's CA confirmed and pinned, password sign-in, sign-out
  revoking the grant, OIDC sign-in, a restart from the keyring with one refresh, another CA
  presented (identity changed), and a revoked grant (back to sign-in, server kept).
- **When:** required before every release; also nightly.
- **Spike gate (first issue):** the harness plus a minimal app proving the 50,000-row register, the
  title bar on each desktop, live theme switching, browser sign-in and Orca. These become the suite's
  first cases.

- **Review captures (issue #81):** `tests/desktop/review/` is how a person or an agent looks at
  a screen before a pull request (§17.6). `up.py` starts the suite's server with a household-sized
  ledger (`SUITE_SEED_PROFILE=review`: a 3,000-row checking account with a positive balance, then
  the server's demo data and the data its README screenshots use: schedules, a brokerage account,
  a house and its mortgage, a stock plan, Needs attention items, an answered agent request, two
  favorite accounts), one
  desktop container (Sway, or Hyprland for the Omarchy theme and its monospace font) with the app
  signed in, and leaves them running. `drive.py` then walks the app through the accessibility
  tree, the keyboard and a real pointer and takes screenshots; `web.py` captures the web app's
  pages from the same server, so the two can be laid side by side. `SUITE_PURSER_IMAGE` runs
  another server image (an unreleased server). `up.py --role off` puts the running environment's
  sign-ins in the state of a device without the person's role (L113), `--role on` back. It is tooling for looking, not a check: nothing
  in it passes or fails a release.

## 12. Versions, packaging and release

- **Versions:** the server's CalVer (`YYYY.M.PATCH`), released the same day as the server release it
  supports. The workspace version in `Cargo.toml` is the one source; `packaging/set-version.py`
  carries it to the AUR package and the AppStream metainfo, and tests fail when they disagree.
- **The window, checked at connect** (#1329, #1330): discovery carries `purser_version` and
  `purser_oldest_client_version` (the server's previous release). The app is supported when
  oldest ≤ app ≤ server; when the server is a release ahead the status line says an app update is
  available. An app older than `oldest` says "Update Purser for Linux to ⟨server⟩"; a server older
  than the app says "Update Purser on the server to ⟨app⟩". A server that reports no release, or
  one the app cannot read, is refused the same way (L28). The check is `purser_release::version`.
- **Identity:** app id `io.github.mlamoure.Purser` for the Flatpak, the desktop file, the
  metainfo, the icon and the windows' Wayland `app_id`; executable `purser-desktop` (`purser` is
  the server's command); AUR package `purser-desktop` (L26). `packaging/app.env` names the crate
  the packages ship.
- **Packages:** Flatpak and AUR, for x86_64 and aarch64. Both install the same files
  (`packaging/linux/install.sh`): the binary, the desktop file (which registers `purser://`), the
  metainfo, the icon and the licence. The icon is the web app's drawing, one SVG
  (`packaging/linux/`) with no rasters: a launcher, a dock and a task switcher find it by the app
  id and draw it at their own size (L124).
  - **Flatpak** (`packaging/flatpak/`): Freedesktop runtime 26.08. Rust is the official toolchain,
    pinned by checksum in the manifest and removed after the build, because the pinned GPUI needs
    a newer Rust than the Freedesktop rust-stable extension ships; the crates are vendored before
    the build, so the build itself is offline. Permissions, and nothing broader (L25): Wayland
    with X11 as a fallback (`--share=ipc` for X11), the GPU (`--device=dri`), the network, the
    Secret Service (`--talk-name=org.freedesktop.secrets`: the refresh token goes there where no
    Secret portal backend answers, §2), `org.a11y.Bus`
    (`--talk-name=org.a11y.Bus`: AccessKit reads its `IsEnabled` status before it publishes the
    app to screen readers; without it Orca cannot see the app in the sandbox, §10), and, read-only
    for §7: Omarchy's theme state (`--filesystem=~/.local/state/omarchy:ro`), the person's
    fontconfig settings (`xdg-config/fontconfig:ro`, where Omarchy keeps its monospace choice) and
    Plasma's `kdeglobals` (`xdg-config/kdeglobals:ro`, the UI font). Portals need none. Inside the
    sandbox `XDG_STATE_HOME` and `XDG_CONFIG_HOME` are the app's own, so the theme code reads
    Omarchy's state under `$HOME`, and the font code (`fonts::user_config_dir`) reads the
    person's configuration directory (`HOST_XDG_CONFIG_HOME`, else `~/.config`) and runs
    `fc-match` against it.
  - **AUR** (`packaging/aur/`): builds the release's source tarball with the system's cargo;
    `packaging/aur/test.sh` builds and installs it in a clean Arch container.
  - **aarch64:** no arm64 CI runner, so aarch64 Flatpaks are built off CI, emulated through
    qemu-user (L27). The AUR package builds natively on the person's aarch64 machine.
- **CI**: fmt, clippy, tests and the packaging-script tests
  on every pull request; the x86_64 Flatpak bundle, as an artifact, on release tags and by hand.
  The desktop suite (§11) is the release gate and runs off CI, with `--app flatpak` (the shipped
  bundle) and `--arm64-smoke` (the aarch64 bundle, emulated: launch, sign in, screenshots).
- **Logs:** the app logs to stderr and to `purser.log` in `$XDG_STATE_HOME/purser/logs` (the
  Flatpak's own state directory inside the sandbox; the folder is private, mode 700). At start a
  file past 1 MiB becomes `purser.1.log`, replacing the one before, so the logs on disk stay under
  2 MiB. "Copy logs" (in the command palette, L32) puts a short header (app and server release,
  packaging, desktop) and the newest 256 KiB of logs on the clipboard, with credentials masked as
  a safety net, and a notice over the page says so (§13, L81).
- **Pilot:** private. CI builds the Flatpak bundle for pilot users before any public release.
- **Public:** soon after the pilot, on GitHub (`mlamoure/purser-desktop-linux`) with the server's
  publication model (one clean snapshot per release), GitHub Releases and the AUR; Flathub at 1.0.
  Going public is also when the server is rebranded "Purser Server" / "Purser Web" (owner,
  2026-12-13), designed then.
- **Licence:** PolyForm Noncommercial 1.0.0, as the server.

## 13. Privacy

No crash reporting and no telemetry (owner, 2026-12-13). The app sends nothing anywhere except to
the person's own Purser server, and opens the person's browser for sign-in. Logs stay on the
machine; a person attaches them to a bug report by hand: "Copy logs" puts them on the clipboard,
and nothing else reads them.

## 14. Decision log

| # | Decision | Owner's words / source |
|---|---|---|
| #69 | Confirm matches shares the bordered cards used across Needs attention. Competing pairs use the native action keys to compare two assignments, confirm them together, and undo them together. | “It's difficult to see the individual needs attention items.” “I think this should be under one category -- "confirm matches". Then, there can be a warning on some matches that have variations.” |
| L1 | A client is the person's window onto their own agent; agent-first stays | 2026-12-13, #1329 |
| L2 | GPUI for every Linux desktop, not Omarchy only | "that's where I want to go as a beta for the linux client" |
| L3 | Appearance follows the desktop theme; no light/dark switch in the app | "esp on omarchy I want to support the user's desktop theme" |
| L4 | Keyboard first, mouse fully supported | "Being keyboard friendly is a first design choice for linux. But we also support mouse." |
| L5 | The focused item is the agent anchor; pick mode only when nothing is focused | Approved with the mock-ups, 2026-12-13 |
| L6 | Docked agent panel; status line kept | Approved with the mock-ups ("yes") |
| L7 | `Ctrl+K` command palette, and the web app gets it too | "Yes, let's do that" (#1334) |
| L8 | On Omarchy the agent is the theme's magenta and the theme accent replaces Purser's green | "yes" |
| L9 | No links out to the web app for what the beta lacks | "let's introduce new features but not link to web for missing" |
| L10 | Beta scope: §5; Accounts list in; Account options and type cards out, expected soon | "your recommendations are fine, but consider we will likely add soon" |
| L11 | No desktop notifications in the beta | "no notifications yet" |
| L12 | Native clients use HTTPS only, with a pinned Purser CA or system trust | #1332 |
| L13 | Charts: server chart reads + one chart kit on `gpui-component` plot | "yes I agree on the chart approach" (#1333) |
| L14 | Sandboxed desktop test suite before every release | "I want everything to be sandbox tested" |
| L15 | Qt 6 / Qt Quick is the fallback if the Orca gate fails | Agreed with the spike gate, 2026-12-13 |
| L16 | Private pilot, public soon; same versions, licence and publication as the server; no crash reporting | 2026-12-13 answers 6–9 |
| L17 | Standard desktop keys complete §6 (Tab/Shift+Tab across regions, Home/End/Page Up/Page Down in lists, arrows on the panel's edge); a command with no key of its own is reached through the palette | Implements L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse." (issue #3) |
| L18 | Pick mode ends with the next item opened (Enter or click), which becomes the anchor; Esc cancels | Implements L5, approved with the mock-ups, 2026-12-13 (issue #3) |
| L19 | Live tokens: refresh a minute before expiry and send the new token on the open socket; answer `auth_required` with a token under 25 s old, else refresh first; on a 4401 close refresh once, and only a refused refresh returns to sign-in | Implements §3.4 and server decision 360 (#1331: "Native clients hold short-lived tokens and must not drop their subscriptions to refresh"); a second refresh on every `auth_required` would loop, since each refresh replaces the token (issue #5) |
| L20 | The register's live read is its head page (newest 200 rows), merged into the rows by id; reads the socket refuses, and every read while it cannot open, are polled every 30 s; the socket is retried 1 s doubling to 30 s, as the web app does | Issue #5 and DESIGN.md §4 ("polls the same reads every 30 seconds"); a socket holds at most 200 subscriptions, so the 50,000-row register cannot subscribe page by page. Issue #7's register revisits the window |
| L21 | rustls's crypto provider is aws-lc-rs (rustls's default, post-quantum key exchange), not the deprecated ring; it builds with a C compiler alone (aws-lc-sys's `cc` build, no cmake) | Issue #4: "rustls's ring provider is deprecated … decide the provider here" |
| L22 | Pairing asks the person to confirm the address and the CA fingerprint before pinning; a later mismatch is "this server's identity changed: re-pair", offering Try again and Re-pair (a new link), never accepting the presented CA | Issue #4, from the server security review of purser PR #1350: "show the server address and the CA fingerprint … and ask the person to confirm it before pinning"; "never as a dead end and never by silently accepting the new CA" |
| L23 | The refresh token is stored per server address with `oo7` (Secret Service, or the Secret portal in the Flatpak); with no keyring it is kept in memory only and the app says so, never written to disk | Implements §2 "Refresh tokens only; never on disk in clear" and issue #4: "store the grant per server address" |
| L24 | One running app: a `purser://` link opened while it runs reaches that window; a link for another server replaces the paired one after the same confirmation | Implements §3 item 8 (one server per install, beta) and the issue's `purser://connect` link handling |
| L25 | Flatpak permissions: display, GPU, network, Secret Service, `org.a11y.Bus`, and read-only Omarchy theme state, fontconfig settings and `kdeglobals`; nothing broader | Issue #13: "Flatpak manifest (portals, Secret Service, network; no broader permissions)". Display and GPU are what any window needs; `org.a11y.Bus` keeps the Orca gate (§10, L15) working in the sandbox; the read-only Omarchy path serves L3; fontconfig and `kdeglobals` serve §7's "Omarchy's monospace font / system UI font". All approved as needed for the agreed theme, font and Orca features (coordinator for the owner, 2026-12-13) |
| L26 | App id `io.github.mlamoure.Purser`; executable `purser-desktop` (not `purser`, the server's command, issue #3); AUR package `purser-desktop` | Proposed with #13 (Flathub verifies `io.github.<owner>` against the GitHub account of §12); for the owner to confirm before the public release |
| L27 | aarch64 Flatpaks are built off CI under qemu-user; the arm64 smoke run emulates only the app | No arm64 runner on the shared CI (#13); the pilot target is an aarch64 Omarchy VM |
| L28 | The app checks oldest ≤ app ≤ server from discovery and refuses a server that reports no release | #1329 §4 (owner: "yes" to the server accepting the previous release's clients); fields from #1330 |
| L29 | The Accounts list has every control of the web page except **Add asset**, which is out of the beta with the rest of account setup. Where the web's sync line links to Settings → Connections ("see Connections") after a provider reported something, the app says what the provider reported ("SimpleFIN reported with the latest sync: Example Bank needs a new login") and links nowhere | Issue #12: "\"Add asset\" is out of the beta with the other account setup"; L9 (owner: "let's introduce new features but not link to web for missing"); Settings is out of the beta (§5) |
| L30 | Sync now's switched-off reason gives the next request's clock time as the web does ("Next request available Dec 14, 2026, 3:00 PM."), in the desktop's own time zone: `chrono::Local` reads `TZ` and `/etc/localtime` (the Flatpak runtime exposes the host's), so no time-zone database crate is shipped. Only when neither can be read does it give the wait instead ("in 2 hours 30 minutes"). The web shows the household zone; the desktop's zone is the person's own clock | Coordinator for the owner (review of PR #22): "keep the web's clock time … keep the wait as a fallback only when the local zone can't be read" |
| L31 | On the Accounts list the group headers and Investments' sub-group headings are items of the one list, so j/k reach every subtotal and a screen reader hears it; Enter on a header folds it; the focused subtotal is the agent anchor (a figure). The folded groups are remembered in `$XDG_CONFIG_HOME/purser-desktop/accounts-list.toml`, as the web keeps them per browser | Implements L4 and L5 ("Being keyboard friendly is a first design choice for linux"; the focused item is the anchor) on the web page's groups (#617: a folded group keeps its subtotal and is remembered) |
| L32 | "Copy logs" is a native-app command in the palette (no key of its own: the palette is its key and pointer path), with that name until the shared command list (server #1334) names it | Issue #13: '"copy logs" action for bug reports'; DESIGN.md §13. The web app has no equivalent (its logs are the server's) |
| L33 | Needs attention is one list of type headings and items: `j`/`k` move, `1`–`9` press the focused card's buttons in order (the numbers show beside them while it has the focus; never while typing), Enter opens the item where the app has it, `a`/`c`/`p` ask. The web's More menu (Skip or Cancel, Edit schedule, Remind me tomorrow) is buttons of their own, so each has a number. A button that opens a panel (Find, Mark paid, Change date, Cancel, link options, merge review, Dismiss all) moves the focus into it: `j`/`k` choose, Enter takes the choice, the numbers press its buttons, Tab reaches its fields, Esc closes it and the focus goes back to the card | Issue #10: "Keyboard: j/k between items, number keys for item actions, `a` asks about the focused item"; implements L4 |
| L34 | Out of the beta on Needs attention, expected with the pages they belong to: the edit-then-accept forms (a recommended schedule's Edit first, a trade rule's Edit & accept, a split's Edit…), which come with the register's row editor (#7) and reuse it (its category picker, recurrence input and split editor); the links to pages not in the app (Inspect the transaction, Inspect both transactions, Details, an occurrence's row, Other uncategorized transactions' Show them); and links into Purser's settings (Repair in Connections, Rules, the account's feed settings, a link rule's Adjust…), which the page says in words instead. Open in register and a bill's name open the account's page (its filters arrive with the register); Edit schedule opens Bills & income | "The beta will move quickly to a full version so missing is okay"; "let's introduce new features but not link to web for missing" (L9, L10); #1329 §3: setup and administration stay in the web app during the beta |
| L35 | Bills & income: `o` shows a schedule's occurrences and `e` edits the focused item; Pause or resume, End and Detect now are row or header buttons and palette commands without keys (amended by L59: a row's actions are its ⋯ menu's items, and Enter opens that menu rather than the form); End's confirmation is a dialog that starts on Cancel; the schedule form is a side sheet over the page (Ctrl+Enter saves, Esc cancels) with dates typed as YYYY-MM-DD; occurrences are rows of the page's list; a link to one schedule (Needs attention's Edit schedule, the web's `?edit=`) opens its form with every status listed | Issue #11: "row actions Occurrences (`o`), Edit (`e`), Pause/Resume, End with confirm … the schedule form in a side sheet with every web field"; L4 ("Being keyboard friendly is a first design choice for linux. But we also support mouse.") and L17 for the keys without one |
| L36 | Charts on Linux: the plot is a keyboard list of days or bars (← → as well as j/k and ↑ ↓; Page Up/Down a week; Home/End), the focused day shows the pointer's hover card, Enter or a click opens a day (a Balance chart day filters the register to it), and assistive technology hears the one-line summary as the plot's name and the focused day as its active item. Only the focused day is in the accessibility tree, so Orca announces the chart as "List with 1 item"; for the beta that is enough, as Orca reads the summary first and then the focused day on each arrow key (no node per day) | Implements L4 and L13: "Data and insights on the graph must be consistent, but user experience can differ based on native experience."; "yes I agree on the chart approach" (issue #6). The one-item list for the beta: coordinator for the owner, 2026-12-14 |
| L37 | The Ask popover opens over the page under the agent bar with the focus in the message: `a`, `c` and `p` open it on the focused item, `Shift+J`/`Shift+K` select rows before asking (up to 20, as Shift-click does), `Ctrl+Enter` sends, Esc closes and returns the focus to the item | Implements L4 and L5: "Being keyboard friendly is a first design choice for linux. But we also support mouse." (issue #8) |
| L38 | Before any agent was ever heard from, the agent keys and tools open the connect steps instead of doing nothing (the web app disables the buttons); afterwards they always ask, and what is asked while the agent is away waits in the queue. The desktop suite reaches the not-connected states by editing its throwaway database (the agent requests emptied, the agent's last contact moved back), and its stub forwards the app's requests with the Purser session the person's sign-in opened, since only a person may ask; both stay in the suite's sandbox | Implements L4 (every action has a key); server #1266 (issue #8). The suite's database edits: "fine (sandbox only)"; the stub forwarding as the signed-in person: "fine, suite only" (coordinator for the owner, 2026-12-14) |
| L39 | (Amended by L109: Create a token… links to Settings › API tokens and an administrator has Not now.) The connect steps say in words that a Purser admin creates the agent's token in Settings → Agents & API, with no link, and leave out the web's "Not now / Hide agent tools" (a Settings write): Settings is not in the beta. An admin way to hide the agent tools is out of the beta until Settings is in the app | L9: "let's introduce new features but not link to web for missing" (issue #8); hiding the agent tools: "out of the beta (until Settings)" (coordinator for the owner, 2026-12-14) |
| L40 | An answer's reference chips for things the beta has no page for (budgets, rules, categories, holdings) are plain labels; transactions select their row, going to its account page when needed, accounts open their page, and schedules open their form on Bills & income (as Needs attention's Edit schedule does, L35). The panel says when in relative words ("just now", "3 minutes ago", "yesterday", then the date); absolute clock times wait for a household time-zone source | L9: "let's introduce new features but not link to web for missing" (issue #8); relative times only: "fine for the beta" (coordinator for the owner, 2026-12-14) |
| L41 | Request done stays an in-window card at the bottom right of the page area until dismissed, with Show what changed, Open in panel and Ask a follow-up; no desktop notification | L11: "no notifications yet" (issue #8) |
| L42 | The Overview is parts in the web's order, each a Tab stop (Sync now, the Net worth chart, the Needs attention tabs and entries, the Spending chart, Coming up and its Bills & income, Recent transactions); inside a part j/k, the arrows, Home and End move and Enter opens; the page opens on the Net worth chart. The Needs attention card is the Needs attention page's model and cards in a preview form (`AttentionPage::preview`): the web card's first three items per tab (the issue says "first item"; the web, which parity follows, shows three) with every button, the number keys and panels of L33; its tabs are buttons; See all N, Review N and See it / See them are entries of its list that open the Needs attention page on their type (`Route::NeedsAttention { type_key }`, the web's `?type=`). Coming up's forecast lines are entries after its rows | Issue #9: "Keyboard: Tab between cards"; "Acceptance: parity with the web Overview minus web-only links"; L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse." |
| L43 | (Amended by L66 and L82: the checklist, New bank accounts and the bank feed line's link are on the Overview.) Not on the Linux Overview: Spending report and All transactions (their pages are not in the beta), the bank feed line's link to Settings → Connections (the line is plain text with its exact time on hover), the administrators' first-run checklist and New bank accounts card (setup), and the Accounts card the web shows below its large breakpoint (the desktop's sidebar always lists the accounts). Net worth's chosen window lasts while the page is open (the web keeps it in its address) | L9: "let's introduce new features but not link to web for missing"; issue #9: "bank feed sync line (plain text, no link out)", "Links only to pages in the app (L9)"; server #1329 §3: "Setup and administration (first run, tokens, connections, Plaid Link, imports, settings) stay in the web app" |
| L44 | Recent transactions' split cell names the main line and the others' count. Server decision 210's grouped split card (the lines grouped Income, Expenses, Transfers and Other, largest first, each group with its subtotal, or each line's share when every line is of one kind and runs the total's way; an account line still waiting for its bank row marked under it; the bank total, "Deposited to" or "Paid from" the split's account) opens on hover and on keyboard focus there and in the register's split cell, where it also says "Click to edit the lines" and, seen from the register of an account one of its lines books to, "One line of a split on ⟨account⟩" with that account's line marked, as on the web. The card is built once: its content in `splits` (UI-free, shared by `register::rows` and `overview::words`), its drawing and its pointer and keyboard state in `pages/split_card.rs`. A Coming up row from a schedule is asked about as its schedule's occurrence with the occurrence's date, read from its schedule (`GET /schedules/{id}`, as the web's `scheduleOccurrence` does) | Built with issue #9; the occurrence date and the card in both places with issue #39: the owner (2026-12-16, "go ahead with the recommendations") on the occurrence date ("Pass the date, the way the web's anchor does") and on the card coming with the register; the #31 merge note (2026-12-16): "building decision 210's grouped split card on hover, and from the keyboard, for a split row in the register and for a split transaction on the Overview, matching the web" |
| L45 | (Amended by L81: the person is named at the sidebar's foot, the status line names the server.) The sidebar names neither the server nor the person: the status line's server item does ("Server: purser.example.com, signed in as alex@example.com, pinned Purser CA", whole in its tooltip and accessible name; the web shows the email in its sidebar's foot). Its spacing follows the web's sidebar, in rems so it grows with the text: its width steps with the window's: 20rem (320px) from an 80rem (1280px) window, wider than the web's 17rem so an account's name and balance fit side by side even in Omarchy's monospace font; 18rem (288px) from 75rem (1200px); 16rem (256px) below, so a narrow window's page keeps its width. The window's width is its own, without the shadow and resize edges a floating client-side window draws around itself; 14px by 20px padding and 20px between the header, the list and the footer (the footer set off by a line); page rows 36px, accounts 32px, groups 28px, sub-groups 24px, 2px between rows, 20px before the accounts; accounts not indented under their group (as on the web), balances in the secondary colour so names lead, a negative one still in the negative colour | Issue #34 (owner's pilot feedback, 2026-12-15): "Remove it from the sidebar and keep the footer. If the signed-in user appears nowhere else, add it to the status line's server item"; "Give it room: taller rows, more space between sections … balances in the secondary text colour so names lead … Keep it keyboard-first and scaled with the desktop's font settings." The spacing and the 320px width, approved by the owner from the PR's screenshots (2026-12-16): "go ahead with the recommendations" (the recommendation: "approve, and widen to 320 px"). The steps are the coordinator's detail call (2026-12-16), made because GNOME's 1260px window at 320px left the page too narrow: the chart's range buttons wrapped and the register showed about 2½ rows. The steps keep the owner's intent (320px so long names fit wherever there is room) |
| L46 | The register reads a page (200 rows, the server's largest `limit`) at a time as rows come into view, at most two reads at once and 40 pages held; the list is as long as the read's total, and the accessible list carries each row's position and the total. It subscribes to its first page and the pages in view (at most three more, once the scroll rests), replacing L20's head page; an answer whose total moved re-reads the pages out of view as they return. The footer counts per page as the web does ("Showing 1–200 of 50,000 transactions") with Previous and Next | Issue #7 (from the spike, PR #14): "Fetch pages on demand as the person scrolls (keep the register's REST paging), never the whole account up front … expose the true row count"; L20: "Issue #7's register revisits the window"; coordinator for the owner (2026-12-14): "subscribe to the visible rows instead", "make the register page or window its reads so the 50,000-row performance gate still passes without full reloads", "label it so ('Showing 1–200 of 50,000'), as the web does" |
| L47 | A register row is one line of the virtual list (two text lines high): Enter (or the ⋯ button, or a double click) opens its menu, the agent's items first, then History, Change category… and the row's actions; `e` opens Edit where the row has it. The forms the web opens in a full-width row under the row (edit, override, void, accept, split, Mark paid, Find transfer, Link transfer, History) open in a side sheet over the page's right side (Ctrl+Enter saves, Esc closes), as Bills & income's form does (L35), so the register keeps its width. The register is the page's one scroll region, between fixed parts above and below it (amended by L55 for issue #50; it replaces "the page scrolls above the register, whose section is about a window high and comes into view when the register is used"); a list narrower than 820 px leaves out the balance column and the row's History button (the balance is in the row's spoken name, History in its menu). Assistive technology's activate (AT-SPI's one action) on a row opens it as Enter does. The category picker and the split editor are one reusable row editor (`pages/editor.rs`) that Needs attention's edit-then-accept forms (issue #26) open; their recurrence input is the Bills & income form | Implements L4 ("Being keyboard friendly is a first design choice for linux. But we also support mouse.") and L35's side sheet on the 50,000-row virtual list, whose rows have one height (the §11 frame-timing gate); coordinator for the owner (2026-12-14): "keep it a component another page can open" (#26). The one scroll region: the owner's pilot feedback (2026-12-16), "the scrolling is also very strange, the individual panes for the registry and the rest of the account page, make it behave strange", and his "agree" to issue #50's layout (L55) |
| L48 | Out of the beta on the account page, expected with the full version: the Merge… panel and Not cleared's reconciliation of split entries, a posted row's reviewed "Edit transaction…" and "Undo edit", the transfer partners offered for a category past the transfer window (the choice records the transfer as the web does when there are none), the "Split like last time?" card's panel (the tag shows), a value change's Undo and a merge record's Unmerge, the split editor's backing rows, Detach and "Takes any difference", Link transfer's "Also link the earlier ones", and a linked transaction outside the held pages | Approved by the owner, 2026-12-16 (PR #31's list): "go ahead with the recommendations"; "The beta will move quickly to a full version so missing is okay" (L10); L9: "let's introduce new features but not link to web for missing" |
| L49 | (Amended by L117: scheduled days are marked under the chart only.) The balance projection's scheduled days (§9) on Linux: `[` and `]` are chart keys (context `Chart`, so never while typing), listed in §6 and the `?` list; Esc lets go of a pinned card before it closes anything else; a pinned card shows whether or not the chart has the focus, as the web's stays on blur. "No pin on touch" holds where GPUI names a tap (`ClickEvent::Touch`), which never pins; GPUI 0.3.16 delivers a tap on Linux as a mouse press (where a touch screen reaches the app at all: its Wayland client binds no touch device), so such a tap pins like a click until GPUI tells taps apart. The scheduled days and their keys apply to the account page's Balance chart, the only chart in the app that marks them (the Overview draws Net worth and Spending, and reads the balance forecast only for Coming up's lines). The desktop suite checks snapping and pointer pinning with a real (virtual) pointer on Sway only; the other desktops have no pointer the suite can drive, and the same paths run in-process on every build | Issue #36 (owner's pilot feedback, 2026-12-16, adopted together with the web in server decision 379): "go ahead with the recommendations"; "Add desktop-suite checks for snapping, pinning, the keys and Orca". L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse." |
| L50 | Search every account is the app's own page (the web's Transactions page is out of the beta): one query field and the matching transactions across every account in the register's row style with an Account column, read a page at a time and live. The field has the focus when the page opens without a query (the palette's "Search…", a new command without a key: the palette is its key, the sidebar's field its pointer path); Enter in the field searches at once and moves to the results; in the results j/k, the arrows, Page Up/Down, Home and End move, Enter or a click opens, Esc or `/` returns to the field, `a`/`c` ask about the focused result. A result opens its account's register at that transaction, selected: the rows dated after its day are counted (one read with `start` the next day and `limit=1`), the register scrolls to that offset and searches that page and, while the day continues, the next (up to three pages); failing that it shows the register filtered to the row's day, as a chart day does. An answer's transaction chip uses the same path. A click opens a result at once (the register's click only selects, L47), since a result has no menu here. **Beta cuts** on this page: every filter beyond the query (Account and posting accounts, Category, Status, Start and End dates, Needs review with its count, the payee tag), bulk actions (selecting several results with Shift+J/K or Shift-click, to ask about them together), and the row's own editing and Add transaction, which the register the result opens has; without a query the page lists nothing (the newest-first list of every transaction is the Transactions page's, out with L10) | Issue #37, adopted by the owner on 2026-12-16 ("go ahead with the recommendations"): "a simple in-app list of results across all accounts … Enter or a click opens the transaction in its account's register, scrolled to and selected … keyboard first: arrows, Enter, and Esc back to the field. Filters beyond the query, and bulk actions, are out of the beta." The row's editing and Add transaction left to the register follow from the adopted simple list; for the owner to confirm |
| L51 | The split card's keyboard path and speech. The card opens while a split row has the keyboard focus in its list (j/k, Tab, a screen reader's focus), as the web's card opens when its cell takes the focus, but not on the row the register put the focus on as it opened (it opens on its first row) until the person moves; Esc closes it until the focus moves to another row; the pointer opens it after resting 300 ms on the split's cell (the web's delay) and it stays while the pointer is on the cell or the card. The card is visual only, as on the web, so a screen reader hears it once: the row's accessible name carries the card in words, groups and subtotals included ("Groceries +1. Split into 2 lines: Income plus $30.00: Refunds plus $30.00; Expenses minus $130.00: Groceries minus $130.00; Paid from Everyday Checking minus $100.00"), where the web's hidden text lists the lines alone. Coming up reads a planned row's schedule when the row arrives (and again when its date moves), so the anchor is ready when the row is focused; the web reads it when asked | L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse."; the #31 merge note (2026-12-16): "on hover, and from the keyboard … an Orca check"; §10: Orca is the reference screen reader |
| L52 | Text columns sized from the UI font. A column that must show a date or an amount on one line (the register's and Search every account's date and amount, the register's balance, the Overview's date and amount, the Accounts list's balance, Bills & income's amount and next due, and the occurrences' dates and amount) is as wide as the widest such text shaped by GPUI's text system in the UI font and size it is drawn with (every month's date with a two-digit day, six figures for an amount, seven for a balance), cached per font family, size and weight, and never narrower than its earlier fixed width, so the layout stays as approved wherever the font fits it; a larger amount or balance widens its own cell (the payee or the name gives way) rather than drawing over its neighbour, and a column's head takes the same width. Columns of words (category, account) keep their widths where there is room and otherwise give way down to a least width (80 px for a category, 60 px for a result's account) before the row would run past its list; their words end in an ellipsis, whole in a tooltip and, as before, in the row's accessible name. The rows take the narrow or whole layout the column heads chose, so the two always agree; when a width change calls for the other layout, the list is drawn again on the next frame. The register leaves out the balance and History when its list is narrower than its columns need (replacing L47's 820 px, which pushed ⋯ out of view in between); Search every account at 820 px or what its columns need. With `PURSER_REPORT` set, the first three rows of the register and of the results report their cells' bounds (`row_cells`) for the desktop suite and the in-process tests. A list narrower than the narrow row (about 500 px in a monospace font: a window about 790 px wide, since the agent panel lies over the page rather than dock beside a register narrower than that row, L55) still runs past its edge, as it did before; fitting it needs another row layout, for the owner | Issue #49 (owner's pilot feedback, 2026-12-16, Omarchy with JetBrains Mono, a category drawn over the amount and every date on two lines): "can you fix this overlap"; §7: Omarchy's monospace font for the whole UI. Measuring from the font, not a wider fixed width, because the UI font and size are the person's (L3) |
| L53 | The live check times its writes against an idle server, and a late update keeps the agent's name. The suite's server is one Purser process: a read the app made as a page opened is still running when a write lands, and the live re-reads wait behind it. The transfer candidates (`GET /matching/transfer-candidates`, which the register reads as it opens, as the web's does) take 7–18 s on the 50,000-row account. Since the columns check (#49) reopens the account page about 5 s before live's first write, that read held the register's re-read to 1.1–1.4 s, on main and on a quiet machine. The stub now counts the app's requests in flight (`/_suite/idle`) and logs each with its time, and each timed write waits until none has run for a second (the polled write too). The register's layout redraw (L52) was not the cause: a layout change reads no page, as an in-process test checks. In the app, a `changed` notice whose row the view does not hold yet is no longer dropped when its second runs out: it waits, with the agent's name, for the update that brings the row, until it is 5 s old (an agent's write announced at once and read back 1.3 s later lost its name) | Issue #55: "The app's log puts the time in waiting for the server's re-read of the register, not in drawing" and "The cause found and fixed (or shown to be elsewhere)"; coordinator for the owner (2026-12-17): "If the cause is not in the app (the suite, the stub, the server image), say so with evidence and fix it where it is"; the live check's own rule (#5): "let its full read finish first, so the timing below measures live delivery, not a page load" |
| L54 | The sidebar's group headings are the accounts list's strongest line, changing L45's look for groups only: the heading (its fold arrow and the type's name) semibold, in the main text colour, at the accounts' size; its subtotal semibold in the main text colour, a negative one in the negative colour; every group but the first after "All accounts" starts 1rem (16px) below the row before it, under a 1px line in the border colour directly above the heading (the first keeps L45's 6px and has no line). Sub-groups (Investments' Brokerage, Retirement, Other) stay small, secondary and indented, so the levels read group, sub-group, account; row heights, widths, account rows, keys and speech are L45's. Linux-only: the web's sidebar is unchanged. The suite's server has one account, so the desktop suite's sidebar check restarts the app on its own synthetic accounts for its screenshot reference | Issue #51 (owner's pilot feedback, 2026-12-16): "the density on the left side panel is better, but I think the categories need to stand out stronger, between sections. Credit Cards, for example." On the issue's recommendation (semibold, main colour, accounts' size; semibold subtotal; a divider and 1rem before each group): "agree, Go ahead." The look approved by the owner from the PR's before-and-after screenshots (2026-12-17): "approved" |
| L55 | The account page has one scroll region, the register, with its own scroll bar (`gpui-component`'s, shown as the theme shows scroll bars); the wheel anywhere over it and every key move only it. Fixed above it: the header (name, facts, Sync now, Show chart / Hide chart), the summary band, the chart, the tabs, the filters and search row with what opens under them (the search help, Add transaction's form, the saved, Not cleared and "Showing ⟨day⟩" lines) and the column heads; fixed below it: Not cleared's total and the footer. The chart folds by its header button or `g` ("Show or hide the chart" in the palette and the `?` list; `c` is Have it change, so `g` for graph); the choice is remembered for every account in `$XDG_CONFIG_HOME/purser-desktop/account-page.toml`, as L31 keeps the Accounts list's folds. Until the person shows or hides it on the page, the chart folds whenever showing it would leave the register fewer than **8 rows**, and comes back at 8½ (so a window at the edge does not fold and unfold it); the rule measures the drawn layout, not a fixed window height, so it holds at any font size and scale (with the in-process test platform's fonts the edge is a window about 1,350 px high, so GNOME's 1216 px suite window starts folded and shows about 14 rows). The Add form, the search help, a match's bank text and the last write's notice, taking room for a while, do not fold it. A window too short for the fixed parts and three register rows lets the parts above the register scroll on their own, beside it and never around it, so every control stays reachable (#38); there the chart (shown, or taking the focus), the search and date fields (taking the focus), Add transaction and `/` bring their part into view, and the parts' buttons take a screen reader's press out of view (`ui::on_press`). Shown while the register has the focus, the chart leaves the focus there; Orca reads the chart as it appears (its plot announces its selected day, as on any page that opens with a chart). No other page nests one scroll region in another: the Overview, Search, Bills & income, Needs attention and the Accounts list each have one, and the side sheets lie beside it. The web keeps its single document scroll: the layout is per platform, the data and controls are the same. **The agent panel beside the register:** docked, the panel must leave the register its narrowest complete row: the compact row L52 allows (no balance or History, the category given way to its least width, with the cleared mark), from L52's measured columns, the same for every page so the panel keeps its mode from page to page. Where docking it would leave less, it lies over the page instead: it slides in from the right (no slide with reduced motion), lies at the window's right edge over the page, below the agent bar (whose Hide panel stays in reach), and the page keeps its full width under it; Esc (from the panel or the page, once the page's own Esc has nothing to close), `Ctrl+.` or Hide panel closes it, and a press on the page leaves it open. The agent's done cards keep to the page's side of it. Where there is room, it docks as before (beside a compact register where the whole row does not fit), and Esc leaves a docked panel alone. Until the person opens or closes the panel (or an answer opens it), it is open where it docks and closed where it would lie over the page, so a narrow window does not open with part of its first page hidden; once chosen, an open panel docks or lies over the page as the window allows. With the suite's fonts the compact row is 505 px (519 in JetBrains Mono) and the edge a window about 1,160 px wide (1,175), so every suite desktop docks it; Sway's narrow floating window in the suite lays it over the page. Linux only: the web keeps its own layout | Issue #50, the owner's pilot feedback (2026-12-16): "the scrolling is also very strange, the individual panes for the registry and the rest of the account page, make it behave strange", agreeing ("agree") to: "Fixed at the top: the header (name and balance band), the chart, the tabs, the filters and search row, and the column heads. The register fills the rest of the window … Fixed at the bottom: the footer … The chart folds … The choice is remembered across restarts. In a short window the chart starts folded … Pick the threshold so the register shows at least about 8 rows, and record it. The keys no longer move the page." The key's letter and the three-row floor with its fallback are this build's choices. The agent panel's rule: the owner approved ("agree, go ahead", 2026-12-17, through the coordinator) "when docking the agent panel beside the page would leave the register narrower than one full register row (the font-measured RowWidths minimum from #52), the panel overlays the page instead: it slides in from the right over the page, the page keeps its full width under it, and Esc or the panel key closes it. When there is room, it docks as today. Linux-only layout; the web keeps its own", keeping the chart's rule as it is (folds below 8 rows, `g` toggles, remembered). The coordinator's decisions (2026-12-17), not the owner's: the full register row is the narrowest complete one, the compact row, which matches the approval's "too narrow for both the panel and a full register row" and keeps the panel docked in more windows, as the agent-first product wants; one width for every page; and the panel closed at launch where it would cover the page, then the person's choice holding while the app runs |
| L56 | Register reads between visits (issue #33). The first read of a register (each new set of filters) is 50 rows, and the rest of its first page is the next read, the 50 rows staying shown meanwhile; later pages stay 200 rows (amends L46's first read). The lists every account page uses (`/clock`, `/categories`, `/accounts?include_balances=true&include_hidden=true`, `/connections`, `/categorize/status`, `/matching/proposed`) are watched once for the app through `reads` and kept live, not read on every visit; signing out or into another server forgets them. The transfer candidates are read with `account=` (only the pairs with a row on this account, as the web's register asks) and after the register's first rows, once per visit and again after the person's own write. A page that closes with no filter set keeps its register's first two pages (400 rows) in memory, never on disk, for the last 5 accounts; the account's next visit shows them at once (`register_loaded` with `kept`), reads its first page again and glows the rows that changed meanwhile, as a live update does, then subscribes as a first visit does. The register's redraw on the next frame (L52) holds the page weakly, so a closed page lets go of its live subscriptions and keeps its register at once, not only once the window draws again | Issue #33's proposal ("Keep the register between visits … Show them at once, then read the first page again in the background and merge it with the existing glow"; "Read the global lists once for the app: through `reads::watch`, kept live"; "Make the first read smaller: 50 rows, then 200-row pages"), scheduled in the owner-approved 2026-12-18 round: "Do the client parts now (account= or no candidate read once #1491 lands, global lists read once, 50-row first page, keep the last accounts' pages)". The counts (two pages, five accounts) are this build's choice: what a reopened register shows and reads ahead, and memory bounded at 2,000 rows. The optional prefetch on sidebar focus is not built |
| L57 | (Amended by L117: the legend has no "N matches to confirm".) The Balance card's footnote sentences become the web's legend (purser#1490, server decision 416): Balance or Amount owed, Forecast · N scheduled or No scheduled transactions, Estimate range when banded, N matches to confirm when one waits (it opens Needs attention, by Enter, Space, a click or a screen reader's press), only with the forecast on; Could dip is its own warning line; the open schedule suggestions (every account's) are no longer said here; the day card ends with "Click to see it in the register" and the chart's name with "Select a day to see it in the register." Each key and the Could dip line is a tab stop that explains itself with the web's words: its tooltip under the pointer, a small card under it while it holds the keyboard focus (GPUI's tooltip shows on hover only) and its accessible description (`ui::hinted`, which the header's type icon uses too). The Linux chart draws no "Starting value plus money added" line, so its key is not shown | Owner (charts rule, 2026-12-18 round): "only necessary details, preferring legends"; pdl #63: "the Balance card's notes become the same legend (chart kit), only necessary details"; decision 210: tooltips on hover and keyboard focus. The focus card is this build's way to give the keyboard what the web's focus tooltip gives (L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse.") |
| L58 | The account page's header says only what is set (purser#1489, server decision 415): the type's icon (the Accounts list's) before the name names the type ("Checking account", "Credit card", an asset's kind) on hover, while focused and to a screen reader, in place of the type's words; labelled fields replace the facts line: Synced through and Last synced ("Dec 18, 2026, 6:02 AM · 5 minutes ago", in the desktop's time zone as L30, the relative words alone where no zone can be read; "Not synced yet" before the first fetch), or Transactions: Entered by hand; a brokerage account's Holdings from; Minimum balance only when set ("no minimum balance set" is gone); a card's Statement closes: Day N. Changing an account's type (Account options › Account type…) stays in the web until the app has Account options (L10) | pdl #63: "the type icon in the header with a tooltip on hover/focus (the icons the Accounts list uses); "Synced through" / "Last synced" fields; drop "no minimum balance set" and the type words. Account type editing stays in the web until Linux has Account options"; coordinator for the owner (2026-12-18): "Type editing stays web-only (no Account options on Linux)" |
| L59 | Bills & income: a row's own actions are one "⋯" menu at the row's end, the register's row menu (L47), on the server's decision 418 (purser#1498). A schedule row's ⋯ ("More actions for ⟨name⟩") offers Show occurrences / Hide occurrences, Edit…, Pause or Resume, and End… (an ended row: only its occurrences); an expected occurrence's ⋯ ("More actions for ⟨name⟩, ⟨date⟩") offers Enter, Override…, Statement… (a card payment), Reset (an override), Update evidence… / Hide evidence, and Skip. The register's rule in both apps: actions go in the ⋯ menu, information stays on the row. Update evidence… is an action (it opens its form under the occurrence); the certainty, what the estimate is based on, is information, so it stays on the row as a disclosure, its badge a button that shows or hides its details ("▸ Estimate", spoken "Estimate, collapsed"), as the web shows it. End… and Skip follow a separator in the destructive style; End keeps its dialog (starting on Cancel) and Skip gets no new one. The hints that sat on Statement, Reset and Skip are their items' tooltips and accessible descriptions; Show occurrences and Edit… show their keys (`o`, `e`). Enter on a row, or the ⋯ button, opens the menu on its first item (Enter no longer opens the form: the row's name and `e` do); j/k and the arrows move round it, Home and End go to its ends, Enter chooses, Esc or a press outside closes it, and the focus goes back to the row; while it is open the page's letter keys wait. Override…, Statement… and Update evidence… open their form under the occurrence as before, with the focus in its first field; Save, Cancel or Esc close it and the focus goes back to the occurrence's row, where the web gives it to the ⋯ button (the Linux list's focus is the row). Not changed: the forms' own Save and Cancel, the page's buttons (New scheduled transaction, Detect now), Needs attention's cards (L33). Amends L35 (Enter, and the row buttons it lists) | The owner, 2026-12-18: "on the Bills & income page -- the buttons should be a single pull down menu, with the "..." like on the register. apply consistently." purser#1498 states the rule and pdl #63 asks for the same menu here, "opened with the pointer or from the keyboard (the register's row-menu key), forms open inline as the register's do". Enter opening the menu is the register's key (L47) applied consistently; the item words and the focus going back to the row are this build's choices. Update evidence in the menu and the certainty on the row: coordinator for the owner (2026-12-18), "apply the register's rule in both apps — actions go in the ⋯ menu, information stays on the row. So "Update evidence…" is a menu item (opens its form inline), and Certainty (what the estimate is based on: information) stays a disclosure on the row, as the web shows it" |
| L60 | How a row got its category, and who linked a transfer, are in its History, not tags (purser#1484, server decision 410): the register and Search every account no longer show the category's source (by a rule, automatic, by AI, manual, schedule) or "auto-linked", and no longer ask for `with_category_provenance` (the server fills `category_source` on a pending bank row without it, for Confirm category). History shows the server's words, which now name the rule, the rename and the reason, with nothing to change in the app | pdl #63: "remove the category-provenance tags (`provenance()` in `register/rows.rs`) and `auto-linked`; History shows the server's new wording" |
| L61 | A scheduled row shows the schedule's calendar icon before its payee (purser#1485, server decision 411), in the register, Search every account and the Overview's Recent transactions: its explainer ("Paid ⟨schedule⟩ (⟨cadence⟩)" or "Expected from ⟨schedule⟩ (⟨cadence⟩)"; what the row is to it, or "You edited this occurrence: the schedule's changes leave it alone." on a pinned occurrence; "Click to open the schedule.") is its tooltip, a card under the icon while the row holds the keyboard focus and shows no other card (a split card or a recommendation's preview), and part of the row's spoken name. A click on it opens the schedule's form on Bills & income (L35's link), as the row's menu item "Open schedule" does from the keyboard (the row, not the icon, is the list's focus). The "scheduled" words under the payee and the "pinned" tag are gone | pdl #63: "icon before the payee from the row's `schedule`; tooltip on hover and keyboard focus; accessible name; `pinned` into the tooltip"; the menu item and the focus card are this build's way to give the keyboard the web's focusable link (L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse.") |
| L62 | (Amended by L118 and L119: no preview has a footer, and a match's shows the row as it will be recorded.) Recommended split, Recommended transfer and Recommended match in the Category cell (purser#1486, server decision 412), in the web's words, with its previews: a split's lines grouped as the split card groups them, the total equal to the row, "Copied from your ⟨date⟩ split of ⟨payee⟩ (⟨amount⟩)" or "Copied from the schedule ⟨name⟩", "Click to accept, edit or say no."; a transfer's other account, its row's date, its bank text and amount; a match's schedule or entry, date, amount, category or lines and difference. A preview opens on hover (after the split card's 300 ms) and while the row holds the keyboard focus (the split card's rules, L51: Esc closes it until the focus moves), and the row's spoken name and the chip carry it in words. The match's and the transfer's chips are words (not controls); their decisions stay buttons. The recommended split's chip is a button, and the row's menu has "Recommended split…": the card's panel is out of the beta in the register (L48), so both open Needs attention on its split cards, where Split like this, Reject and the lines are. The "Split like last time?" tag is gone; the server offers no split while a match is proposed. Needs attention's cards keep their own layout (a split card already lists its lines); their buttons' previews are not built here | pdl #63: "\"Recommended split / match / transfer\" chips in the Category cell; the preview opens on hover and when the focused row has one (keyboard first), Enter opens the card, Esc closes". Enter stays the row's menu (L47), where "Recommended split…" opens it; opening it on Needs attention is this build's choice, for the owner to confirm |
| L63 | A register row's Recommended transfer is its own open card (purser#1491, server decision 417): the rows carry `transfer_card`, and the account page no longer reads `GET /matching/transfer-candidates` (amends L56's `account=` read, which goes). A pair a person's save just answered (`transfer_candidates`, decision 242) stays the row's recommendation, as the web keeps it, until the row's card exists (for the page's visit). A one-sided bank row with no recommendation offers "Find transfer…" in its menu, which reads that row's pairs over its whole history (`?transaction=<id>`) only when chosen and lists them in the side sheet (L47), each in the recommendation's words with Link transfer… (the Link transfer sheet, as from the row's card) and Not a transfer; with none, the sheet says so. Linking or rejecting a pair takes it off the row at once. "Find transfer" (no dots) stays the manual transfer's bank-row search | Coordinator for the owner (2026-12-19, D8 approved 2026-12-18): "stop reading /matching/transfer-candidates on the account page; the row's card drives Recommended transfer; "Find transfer…" in the row menu for a one-sided bank row with no card reads ?transaction=<id>; keep a just-entered row's save answer as its recommendation, decision 242, as the web does"; server decision 417: "older rows use Find transfer… from the row menu" |
| L64 | Memo (purser#1487, server decision 413): a row's second line is the person's (or an agent's) own memo, never the bank's text, in the register, Search every account and the Overview's Recent transactions; a transfer shows its payee and memo under "Transfer to X". The bank's text is read in the row's History, after Created, as the web words it ("Bank text" from the feed, "Imported text" from a file, "Text entered" for an older manual transaction's description; none for rows Purser made). Add transaction and the manual transaction's Edit sheet have a Memo field in place of Description and send `memo`, never `description` (the server refuses it on manual writes). The search field and its "?" list say "bank text" where they said "description" | pdl #63: "second line shows the memo only; memo in the row editor and the manual-transaction form; History shows bank text"; coordinator for the owner (2026-12-19): "rows show the memo as the only second line; add/edit forms send `memo`, never `description` — the server now refuses `description` on manual writes; History shows the server's bank text" |
| L65 | Every posted or pending row the Edit sheet does not open (a bank row, a posted manual transaction) takes a memo from its menu: "Memo…" opens one field in the side sheet (L47), Save writes it alone (`PUT /transactions/{id}/memo`: no correction, no review, even on a posted row; empty removes it), and Esc cancels. The web sets it in Edit transaction…, which is out of the beta here (L48) | Server decision 413: "add or change a memo on any transaction … (no correction is made, even on a posted row)"; without it a Linux user could set a memo only on a manual transaction before its bank row; the single field is this build's choice, as the web's memo-only change saves with `PUT …/memo` |
| L66 | Native workflow expansion supersedes the beta omissions in L10, L29, L34, L43, L48, L50 and L62. Preserve the origin when inspecting selected transactions. Reuse the register editor and server previews. Use the platform file chooser for imports and exports. | “if the api allows it, then the client should be able to do it.” First-party clients support the operations available to the person, subject to the same server checks. |
| L67 | Device authorization follows server decision 420. A sign-in change discards the previous page, retained origin and drafts. Never store an administrative API token for app use. | A refresh keeps the same grant. A new sign-in may belong to a different person. |
| L68 | Linux review (#77). Compare complete tasks against the web, including clarity, discoverability and keyboard effort. Use native tables, desktop colours and focus restoration. Keep the same server actions and meanings. Review-only controls and illustrative data stay outside the product. | Owner: "The native apps can deviate from the web, if it's a improvement in experience in the UI or UX. But it cannot be worse." |
| L69 | Users and Your account follow server decision 423 (#79). Add user takes no password: it shows the one-time code and address to hand over, or creates an SSO-only user without a code. Reset password says that it ends the old password and every sign-in; nothing cancels a code, and an unused code past its time reads "Code expired". Your own row leads to Change password. Settings names that page "Your account", as the web does. | The owner approved the shared design on 2026-12-23 (server #1556). |
| L70 | The design language (§17, issue #81) is the standard for turning a feature of the shared design into a Linux screen: the web fixes what a page does and says, this app decides how it looks and behaves, following GNOME's and KDE's guidelines and the running desktop where they differ. It grows by pull request. Parity work built to it is the builder's to decide; the owner is asked only where a change goes beyond the web or reverses a decision made for a product reason. Where §17 differs from an earlier row here (typed dates in L35, the chart's fold in L55), the earlier row holds until the pull request that builds the rule amends it | "you can deviate from the web UI, to make a desktop native experience, especially to match the design language ... of the given operating system. So in this case, how Linux users expect their apps to look and feel." "The key is not just to do this, but also to document the design language that we're trying to establish". "I'm not going to review your suggested changes to bring parity, unless you feel my input is needed." (2026-12-24) |
| L71 | A scheduled row's calendar icon (L61) is its own tab stop: its explainer shows under the pointer and under the icon while the icon holds the focus, no longer while its row is merely selected, so the first row's card does not cover the row below when a register opens (review finding S8). The row's spoken name and its menu's "Open schedule" still carry it; Tab from the register reaches it. In the register and the Overview's Recent transactions; Search every account shows the hover explainer only, as before. Amends L61 | Builder's choice under L70; the web's icon is a focusable link whose explainer shows on hover and on its own focus |
| L72 | Asking first and staying put (review findings A11, S1, A15). The split editor's Remove the split asks in place, in the web's words ("Remove this split? The row goes back to one category, Uncategorized, and the bank rows that backed its account lines come back as they were."), starting on Keep split, with Esc keeping it and its buttons in the desktop's order (L79). Account options asks in the confirmation dialog (`kit::dialog`, L79) before switching where a brokerage account's holdings come from and before flipping the feed's sign, in the web's words, the button named for the action ("Enter holdings in Purser", "Take holdings from SimpleFIN", "Flip the sign", "Stop flipping the sign") and the focus on Cancel. Hiding or closing the account on screen keeps its page with its badge; the page goes back to the Overview only when the accounts are gone (signing out). An account with no transactions and no filter says "No transactions yet. Connect a bank feed or import a file to see them here." | Builder's choice under L70; the web asks the same questions (`SplitEditor.tsx`'s `confirmingRemove`, `AccountHeader.tsx`'s `window.confirm`), stays on a hidden account's page, and uses those words for an empty ledger on the Overview (its register says "No transactions match." for an empty All activity too) |
| L73 | Fixes from the Linux review (#81) that a person notices: a chosen tab, segment or toggle is drawn chosen as well as announced pressed (X2), and Investments' push buttons and links are announced as buttons and links, its menus as expanded or collapsed (X17); Connections reads Plaid only when the server says it is on (G2); mapping a discovered bank account starts from the server's proposal (name, type, path, starting from the bank's balance), offers existing accounts in the feed's currency with the day Purser proposes importing from, and shows why the type is proposed and the duplicate warning (G3); a recommendation's Match and Not this one stay whole in the category cell, its label giving way (A6); Bills & income's names start at the left and keep their share of the row, the amounts and due dates never cut (B1), View forecast opens the account with its 30-day forecast on and the chart shown for that visit (B4), and Update evidence has Cancel and closes once saved, the focus back on the occurrence (B5); inside a Spending category its own rows read "⟨name⟩ (not in a sub-category)" without View transactions, since Transactions lists a whole subtree (P4); Vesting lists fully vested awards (I2); the Sold totals are by term (I4); AI categorization says it is loading or why it failed before saying it needs an administrator, and activating a transfer rule that links nothing saves without asking (G11); a late bill's name opens it (N6) | Builder's choice under L70; each is what the web does (`Connections.tsx`, `MapFeedAccountForm.tsx`, `WhereItWent.tsx`, `Vesting.tsx`, `Tax.tsx`, `Rules.tsx`, `OccurrenceCertainty.tsx`, the web's `?forecast=30`) |
| L74 | The kit's controls and values (issue #81, `kit::controls`, `kit::values`). The four buttons are `gpui-component`'s with Purser's tokens: the main action filled in the accent (its hover moves away from the label's colour, so its contrast only grows), standard bordered, quiet with a fill on hover and the focus ring, destructive tinted with the negative colour; a link is underlined in the accent and announced as a link. Every `ui::button` and `ui::command_button` is now a standard bordered button, except a label of one or two symbols ("×", "⋯", "?"), which is quiet; the agent bar and the status line ask for quiet ones. The kit's other pieces draw with the same kinds: the sheet's Save and the dialog's action are the main action (destructive where the dialog deletes), their Cancel standard; the page header's Back and Forward are quiet icon buttons and its breadcrumb is a link; a notice's Show details and Close are quiet. Tabs and the segmented control are `gpui-component`'s tab bar (underline; raised segment on a track of the border colour), selected to assistive technology by the same index that draws them; a toggle chip is a toggle button, pressed when on; a state pill names a state in its semantic colour. Values are written as §17.4 says, in the web's words (`formatDate`, `formatMoney` with the currency's minor units, so a yen amount has none, `relativeTime`, `changeWords`, `shareOf`, `labelFor`, `pathLeafLabel`); a period is "December 1 to 24, 2026" (§17.4) where the web says "December 1 to December 24, 2026"; a time is "Today 9:42 PM", "Dec 19, 6:30 AM" | Builder's choice under L70. The web draws bordered buttons, filled primary buttons and green links (`components/ui`), and formats values in `frontend/src/lib/dates.ts`, `money.ts`, `relativeTime.ts`, `labels.ts` |
| L75 | Spending on the kit (issue #81; the web's `pages/Spending.tsx`, `spending/WhereItWent.tsx`). The period line is the period and its comparison in words ("December 1 to 24, 2026, compared with November 1 to 24"); the tiles' second lines are the web's sentences ("$3,116.08 less than November"; Left over adds "N% of income"), from the spending chart read. The periods are a segmented control (five that fit; Custom dates and Accounts beside it are the list filters of L99); Refresh goes, the page being live. Where it went is the kit's table: Categories or Payees (the web's words) as a segmented control; per row a share bar, the share in whole percent, the change as a sentence in its own column (under the name in a narrow window), the amount, and one View transactions link; by category the rows are the chart read's bars (the server's shares and changes), and a category opens under its own row, several at once, with the parent's own spending as "Housing (not in a sub-category)" and no link, as the web does. Keys through the registry: j/k and the arrows move, → opens the focused category (or steps into it), ← closes it (or goes to its parent), Enter opens its transactions, a click on a row opens or closes it; `[` and `]` step the period: one that starts on the first of a month moves by its whole months (This month back is all of November), any other by its own number of days, never past today, landing on a preset where one matches | Builder's choice under L70. The web opens sub-categories in place with a chevron and has no keys of its own; review findings P1, P3, P5 and X18 (K6: "Budgets, Spending, Rules and Investments get the keys the other pages have (j and k, Enter, n, / and [ ] for the period)") |
| L76 | The Accounts list on the kit's table (issue #81): Synced through and Last synced in place of the Type column, as the web's `AccountsTable.tsx` has since purser#1489; the type's icon names the type on hover and in the row's spoken name; the hidden and closed badges sit beside the name. Last synced reads "Today 6:02 AM · 5 minutes ago" (§17.4's time) where the web says "Dec 24, 2026, 6:02 AM · 5 minutes ago". The list keeps its roles (a list box of list items), keys, folds, glow and pointer paths | Builder's choice under L70. Review finding A14; the web's `GroupedAccountsTable` (detailed variant) |
| L77 | One form pattern, the side sheet (`kit::sheet`, issue #81): its title names what it changes ("Add transaction · Checking"), the body scrolls, the footer stays with its notes, the error and the buttons, Ctrl+Enter saves and Esc cancels from any field, Enter in a text field moves to the next control, and closing gives the focus back where it was. Bills & income's form (beside the page, L35) and the register's row forms (over the page, L47) draw through it; Add transaction moves into it from the row of unlabelled boxes above the register, with labelled fields (Date, Payee, Category or account, Amount with Money out / Money in, Memo) and the focus in Payee, the first field without a default, as the web's autofocus. Fields are `kit::field::Field`: a label above, "optional" beside it, help and the field's error under it | Builder's choice under L70 (findings X4, X6, A5). The web opens Add transaction as a form above its register (`AddTransaction.tsx`), its labels small above each input |
| L78 | Dates and menus. Every date is the date field (`kit::date_field`): the date in words, typed in several forms (`t` today, `+` / `-` a day), a calendar from `gpui-component`; it amends L35's typed YYYY-MM-DD for the register's start and end dates, Add transaction's date and Bills & income's Starts from and Last date. A row's menu (`kit::menu`) opens under its row and above it where there is no room, at the pointer on a right-click, and from the Menu key and Shift+F10; each item shows its key; Esc closes it and gives the focus back to the row, however it opened; a Copy item and Ctrl+C copy the selected rows as tab-separated text. The register's History button goes: History is the menu's third item, as L47 ordered it. Shift-click selects the range from the focused row and Ctrl-click adds or removes one row (Shift-click toggled one before) | Builder's choice under L70 (findings X5, X9, X10, A7). The web uses the browser's date input (its own calendar) and a "⋯" dropdown per row with History also a button on the row; it has no right-click menu or row copy |
| L79 | Confirmations (`kit::dialog::Confirm`) name what will happen in the web's words, start on Cancel (L35) and carry the action's name on the button ("Delete", "Unlink", "Skip"; the register's said "OK"); a sheet's and a dialog's buttons follow the desktop (§17.5): Cancel then the action on GNOME and tiling desktops, the action then Cancel on KDE Plasma, at the trailing edge | Builder's choice under L70 (§17.5). The web's confirm dialogs put Cancel first and the action last, and its forms put Save before Cancel |
| L80 | Getting around (issue #81, findings X11, X12, O2). The app keeps a history: Back and Forward buttons at the left of the page header, Alt+Left and Alt+Right, the mouse's side buttons, and the palette's Back and Forward. One step back or forward shows the page itself as it was left (filters, scroll, selected row, drafts); further back, the page opens again from its route and restores the view it saved (`Page::save_view`; the Overview saves its scroll and chosen rows, the other pages adopt it with their area work), so hidden pages do not keep their reads alive. Fifty pages are kept. Back with nowhere to go says so. Esc still goes back from a drill-down (a report's transactions, a holding, a settings section), as the one "← Back to …" did. A sign-in change clears the history (L67). Back and Forward live in the page header on every desktop, GNOME included, not in GNOME's header bar, so they are in one place whatever the desktop (§8). The page header has the parts of §17.4 in its order; the Overview uses it, and the shell draws Back and Forward above a page that does not yet. A link to a transaction opens its account's register at that row (the Overview's Recent transactions and Coming up) | Builder's choice under L70. The web has the browser's Back and Forward and history (every page is an address); its header is the page's own |
| L81 | (Amended by L131: the sidebar's foot is one row with a menu.) Feedback (findings X13, X14, X15, S2, S3, S5, S6). A result or a refusal is a notice where the person is looking (`kit::notice`): the web's words for the case, an optional action, "Show details" for the server's text; an error from the server reads as a sentence (what went wrong, what to do), never as "the server answered 404: …". A command that cannot run where the focus is says so in a notice over the page ("Add transaction is not available on Overview. It works …"), and Sync now from the palette or the sidebar runs on the Overview. The status line shows only what is true and fits whole: the live state, the server and its trust (short, its whole words in its tooltip and accessible name), the bank feeds ("Bank feeds: 2 of 2 active", "No bank feeds", left out until read or when the read is refused), the agent, the keys for the view; the server opens Settings › Signed-in devices, the feeds Settings › Connections, the agent its panel. The signed-in person moves from the status line to the sidebar's foot, a button to Your account beside About and Sign out (amends L45: the owner's #34 words asked for the person in the status line only "if the signed-in user appears nowhere else"). The sidebar says "Could not load the accounts." or "No accounts yet." under All accounts, and remembers folded groups in `$XDG_CONFIG_HOME/purser-desktop/sidebar.toml`. An inert copy shows the web's "This copy is inert: no bank syncs and no outbound calls" above every page (`/auth/me`'s `inert`). A list the Overview reads again keeps its rows until the answer comes | Builder's choice under L70. The web shows its results beside the control, its errors as `detail`, the email at its sidebar's foot, the inert banner above every page (`App.tsx`) and remembers the sidebar's folds per browser (`purser.sidebar.collapsedGroups`); the web has no status line |
| L82 | Commands, keys and About (findings X18, S4, O1, O3, O4, O5). The palette has every Settings section ("Settings › Connections", one registry command), Your account, Add account…, Add asset… (the Accounts list with its form open), Account options… and Reconcile… (on an account's page), Back, Forward, About Purser and Quit. The standard keys beside the single letters: Ctrl+F as `/`, Ctrl+N as `n`, Ctrl+, Settings, F1 as `?`, Ctrl+Q Quit. About is a dialog (palette, the sidebar's account menu, L131): name, version, the licence (PolyForm Noncommercial 1.0.0) and the source code, each opening in the browser through the portal, and the main libraries' licences; the full list of every crate's notice is not yet packaged with the app. The Overview has the web's Finish setting up checklist (administrators; each open step with its reason and link, Dismiss remembered in `overview.toml`) and New bank accounts card (each waiting account, Map or ignore), amending L43; the Including unvested lines sit at the foot of the Net worth card; Recent transactions keeps the category beside the payee (each a column of words with a maximum width), Pending beside the payee, and the agent's pin as its icon | Builder's choice under L70. The web: `components/FirstRunChecklist.tsx` (Dismiss per browser), `components/SourceFooter.tsx` on every page, the Dashboard's cards; it has no palette or desktop keys (the browser's own) |
| L83 | Every dated chart has a value axis and every chart a legend (review finding X16, U5; K8): the plot's highest and lowest value in short form on faint lines ("$18.7k", "$14.6k", the web's `formatMoneyCompact`) and one round value between them where there is room, as the web's balance chart and its investment charts' `valueSteps`; the Balance chart of a brokerage account draws the "Starting value plus money added" line and its gain bracket and keys Value and Starting value plus money added (amends L57, which left them out); the budget chart keys its bars as the web's figure caption does; a chart with nothing to draw says the web's sentence for it ("No balance history yet.", "Not enough history yet to draw a trend.", "No transactions yet: net worth history starts with the first one.", "No spending in this period." and on the Overview "No spending yet this month.", "No lines for this period yet."; the web hides an empty budget chart, the Linux card keeps its title with that sentence, the words of the web's lines table) | Builder's choice under L70. The web: `TrendChart.tsx` (high and low labels, `axisSteps`), `BalanceCard.tsx` (`putIn`, the gain gap), `BudgetChart.tsx` (figcaption), `NetWorthCard.tsx`, `SpendingCard.tsx`, `WhereItWent.tsx`, `LinesTable.tsx` |
| L84 | The investment charts (Investments' value, performance and mix over time) are lists of days as every chart (L36): ← → and j k step, Page Up and Page Down a week, Home and End, a click steps to the day under the pointer; the pointer and the focused day show the same card (the date, then each line drawn with its swatch and value); a screen reader hears the summary as the list's name and the focused day as its active item. The "Previous date · date · Next date" row under them is gone (finding I10). The legend names each line drawn, the money-added line dashed; returns read with two decimals ("23.78%"), as §17.4 writes a return; each asset class keeps one colour on every chart (finding I7), from the theme (§9) where the web has a fixed palette; a read without two days says the web's sentence ("No value in this period.", "No growth line for this period.", "No mix for this period.") | Builder's choice under L70. The web: `PerformanceChart.tsx` and `HoldingPerformance.tsx` (the trend chart's hover card and keys), `AssetMixChart.tsx`, `lib/labels.ts` (`assetClassColor`) |
| L85 | The budget chart is the web's: per group its heading, per line its name and "$106 of $75" (whole units, red when over) over a bar measured against its own budget on one scale for all bars (`chartBars`), with the scheduled part, where the budget ends and the even-pace tick; the bar is one piece a table cell can draw (the next phase moves the bars into the budget table). The Spending page's month labels carry the year on the first bar and each January ("Dec 2025", "Jan 2026"; finding P6). The account page's Balance chart is the shorter chart, 170 px of plot (and the row of scheduled days) with its tiles on one line, so it can show by default; when it folds is still L55's rule | Builder's choice under L70. The web: `BudgetChart.tsx`, `budgets/model.ts` (`chartBars`), `spending/MonthChart.tsx` (`monthLabel(month, i === 0 \|\| january)`) |
| L86 | The account page as one Linux page (issue #81, design P1, findings A8, A12). The page header (`kit::page_header`): Back and Forward, Accounts › the type icon, the name, its badges (and a brokerage account's kind and tax type pills, as the web), the facts on one line with Sync now, then the balance, Account options and Add transaction as the page's main action. The Balance chart is the short chart with its figures in a column beside the plot (from a 760 px page; above it below that) and is shown by default: with the one-line header, the one-line balance band and one filter row, a 1,000 px window shows the chart and at least eight register rows, so L55's fold now happens only below that (the in-process test platform draws every line taller: there the same holds at 1,150 px). Show chart / Hide chart sits at the end of the views' tab bar, so it stays in one place whether the chart shows or not; "Upcoming and estimate details" opens in place at the end of the legend's line, its Update evidence form in the side sheet (As of a date field starting on today, the sources in words). The views are tabs with their hints; one filter row: the search and its "?", All / Pending / Posted as a segmented control, one "Any date" control with presets (`kit::filters::DateRange`; the web has two date inputs and no presets), Needs review and Show voided as toggle chips, and Merge… only while split entries wait, as the web's `canMerge`. A row's fixed category label (Value change, Money put in, Opening balance, Starting balance, Balance adjustment, Securities trade, Merged, Voided) and its tags explain themselves in the web's words on hover and while focused (each its own tab stop, as L71's icon). The category cell is a quiet button (Uncategorized bordered) A loan's or an asset's page (its cards above the register) scrolls as one, cards first, then the register at most the window's height; the one-scroll-region rule (L55) stays for the accounts whose page is the register; a loan with terms draws no balance chart and no Show chart (its payoff chart stands for it, as the web's `AccountRegister.tsx`). The page header keeps Back and Forward with the title, and the title with its facts takes one line before the menu and the main action, which wrap under it (`kit::page_header`). | Builder's choice under L70. The web: `pages/AccountRegister.tsx`, `components/register/AccountHeader.tsx`, `components/BalanceCard.tsx` (the `<details>` disclosure), `components/OccurrenceCertainty.tsx`, `components/register/RegisterRow.tsx` (`Explainer`) |
| L87 | Transactions acts on its rows as the register does (issue #81, findings T1–T5, design P7). Each row's account has a hosted account page (`AccountPage::hosted`) that draws nothing of its own: the register's row menu, sheets (edit, void, split, history, Mark paid, Find transfer, Link transfer, accept), questions and writes open over Transactions, so nothing needs "Open in register"; Enter opens the row's menu here as in the register (Search keeps Enter opening the register). Changing a category is one pick in the row's category cell (the register's picker and its rules for a posted transfer and a transfer's partner); a recommendation's decisions are buttons on the row. The account's name is a link to its register at the row. Selection is the desktop's (Shift-click, Ctrl-click, Shift+J/K, Space): a bar then offers Change category… (its preview and result in the side sheet), Inspect or ask the agent, Copy and Clear selection; the old "Select multiple" mode and the row actions above the table go. Add transaction opens the register's sheet with an Account field first (the filter's account, else the first checking account) and keeps the page, its filters and its scroll. The filters are one row: the full page of Include and Exclude rows becomes the posting-account filter (`kit::filters::AccountsFilter`), shown while one is applied as the web shows its popover; the typed dates become one "Any date" control with presets; Needs review a toggle chip; the payee a removable chip. Rows are the register's height and a date in the current year drops its year (§17.4) in every row list Needs attention's "Open in register" opens the account's register with Needs review on (`Route::AccountReview`, the web's `/accounts/<id>?needs_review=true`), no longer Transactions filtered; the agent panel's "Transaction history" opens the row's History in its register's sheet. | Builder's choice under L70. The web: `pages/Transactions.tsx` (its `RegisterTable` with `acrossAccountsRow`, `PostingAccountFilters`, the payee tag) |
| L88 | A brokerage account opens on tabs, as the web's `AccountRegister.tsx` for a brokerage account: Holdings, Performance, Allocation and Tax are the Investments views scoped to the account, drawn under the account's header and chart without their own title row or top tabs (their sub-views and the extra Positions, Vesting and Realized gains tabs stay), and Register is the register. It opens on Holdings unless something asks for the register (a transaction to show, Add transaction, the search). The header's "Open holdings" button goes (the Holdings tab is it); the summary band's holdings line switches to that tab. The kind and tax type show as two pills first in the facts line The account's tabs also carry Positions, Vesting and Realized gains, the bar scrolling with its overflow menu where they do not fit; inside the account's page the Investments view draws no page header, no tabs, and on Holdings no figures or portfolio chart (the account's balance and chart are above), only its toolbar and table. | Builder's choice under L70. The web: `pages/AccountRegister.tsx` (`AccountTab`) |
| L89 | The split editor (finding A13): "Put the rest on Uncategorized" (the web's `putRest`) shows while something is left to assign and gives it to spending's or income's Uncategorized, on the line that has it or a new one; an account line's bank rows load as soon as it names an account and an amount, as the web's `BackingCandidates` read, with "Loading bank rows…" meanwhile, so "Find bank rows" goes; a bank row's date and amount are written as values (§17.4) | Builder's choice under L70. The web: `components/SplitEditor.tsx` |
| L90 | Account options (findings A4, A10, A16; P1). The account page's Account options is a menu anchored to its button (and a right-click on it, the Menu key, Shift+F10) with the web's items in its order and words ("Set minimum balance…" or "Change minimum balance…", "Close account…" last in the negative colour), plus the Linux page's Secured by…, Starting balance from bank…, Reconcile… and Merge split entries…; Bank feed settings… only for an administrator (`/auth/me`'s scopes), as the web. Each option's form opens in the side sheet with labelled fields instead of a page of words: the date fields start on today ("As of" no longer starts blank), choices are lists or segments in words, Rename's path is behind "Change the path…", Merge's entries and bank rows are check boxes. The web saves a holdings or feed switch the moment it changes; here the switches are check boxes saved with the sheet's Save, the two with consequences asking first in the web's words (L72). Close account is the sheet itself as the question (the web's panel is): it shows the live balance and "Purser will post a final balancing transaction of $X to this category" with a searchable category picker, and its button carries the action's name in the destructive colour. Hide and Unhide act from the menu at once; Reopen asks first ("Reopen this account? It will accept writes again."). Results read as the web's sentences ("Balance set: a change of +$704.35 on Dec 24, 2026.") in a notice under the card, never a field dump. F2 is Rename (§17.4) | Builder's choice under L70. The web: `components/register/AccountHeader.tsx` (the menu, its panels under the header, `window.confirm` for the switches and Reopen); it has no Reconcile or Starting balance in this menu (Merge is beside the filters) |
| L91 | The loan page (findings A1, A9, A16; P2). Between the header and the register: the Loan card (the terms line with Secured by as a link, Record balance… as the page's main action with `r`, Change balance…, Edit terms… or Add loan terms…, the four figures in tiles) and the Payoff card (the chart kit's payoff chart, the what-if beside it where the window is wider than about 1,180 px and under it otherwise, the comparison table under both). The what-if reads its fields 250 ms after typing pauses, as the web's debounce, and the chart, figures and table show its answer until Clear; its fields have no example in them (an example reads as a value). The Loan payoff page and the header's Loan payoff button are gone into the page. Loan terms is a sheet with the interest category picker, Delete terms… and the rate periods as a table with Edit…; a rate change has its own sheet with Delete rate change…, which asks first (the web deletes a rate change without asking) | Builder's choice under L70. The web: `pages/AccountRegister.tsx` (`AssetPanel`, `LoanPayoffCard`, `useLoanWhatIf`), `components/loans/LoanSummary.tsx`, `LoanTermsForm.tsx` (the rate editor inline in the form, `window.confirm` for Delete terms) |
| L92 | The property page (findings A2, A16; P2). Between the header and the register: the Asset card (its facts line by line in the web's words, the stale-value warning, the equity line, Record value… as the page's main action with `r`, Change value…, Edit details…, Sell or dispose…, the loans it secures with their links, Unlink and Link a loan) and the Equity card (equity and the share you own, the chart kit's equity chart, Built from as a table, the principal paid this year). Sell or dispose previews first, says the write-off warning where no proceeds are recorded, and closes with a destructive "Close asset" (the web's "Confirm and close"). Add asset on the Accounts list opens in the sheet and then opens the new asset, as the web | Builder's choice under L70. The web: `components/AssetPanel.tsx`, `EquityCard.tsx`, `AddAssetForm.tsx` |
| L93 | The holding page is one page read top to bottom (issue #81, design P3, findings I1, I2, A3): the header (Back and Forward, Investments › account, the symbol, its name, the account and whether its holdings are entered in Purser or come from the feed, the price and the day of it), "Also held in" with each other account a link, the figures as tiles (Shares, Value, Cost basis, Unrealized gain, and Unvested, not in balances, when it has an award), Performance (its periods and Compare with…, over the chart), Lots, Vesting, then Positions and Events when the person opens them. The tabs it had (Positions, Vesting, Realized gains, Open lots, Closed lots, Events, Lot details, Lot return) are gone: Lots is one table with its Total and the shares Not in a lot, "Show closed lots" a toggle chip that adds the broker's closed lots as a second table (Void… in its row's ⋯, behind a question); a lot's details open in the side sheet over the page (Enter on its row, or its ⋯), with Name the plan… and Ask the agent…; Realized in this year is the line under the lots. Vesting is three figures, then per award its name (Rename…), its grant and schedule in words, a bar of its vests and a table with its total, each vest's status ("Next · in 81 days", "Due, not recorded") and a link to its lot; a fully vested award folds its schedule behind Show schedule. The ⋯ holds What if I sell…, Record price…, Classify…, Import lots…, Show positions, Show events, Dates and benchmarks… and Refresh; Edit positions (only where the server takes position changes) is a menu of the position's own actions (the web's, then the Linux-only Record sale…, Record vest…, Transfer shares out… and Rename… kept under L66; Reopen… on a closed position) and Add position…. | Builder's choice under L70. The web: `pages/Holding.tsx`, `pages/holding/*` (its drawer for a lot's details, a checkbox for closed lots, `window.confirm` before Void, an Edit positions link to the account's Positions tab; no menu: Record price, Classify, Events and Positions are Linux's, kept from before) |
| L94 | The holdings table is `kit::table` for every column set (findings I6, I10): the web's columns and their words ("Shares", "Value", "Total gain", "You added", "vs SPY"); an account is a heading row with its figures that folds (▸, → and ←, Enter), an account group, tax type ("Taxable · gains are taxed when you sell") or asset class a heading with its total; the Cash row with its weight; a holding opens to its lots (or, across accounts, to each account's part) in the same columns, then its shares Not in a lot; its tags as pills, "manual price" and "not a ticker" explained on hover and keyboard focus; a figure the server could not work out is "—" with why. Find a holding filters the rows; Group by, the column set (Simple, Performance, Tax as a segmented control, the person's own sets and New column set… under Your sets ▾) and, for a set with period columns, the period are in one toolbar with As of (the date field); headers sort, a second click turns the order round. The stale and unpriced holdings are a notice with Open Market data. The scope, grouping, column set and period are kept between visits in `investment-view.json` of the config directory. The earlier Linux sets "Gains" and "Detailed" and the columns Price source, Cost source and In transit are gone (the web's three built-ins; in transit is a pill on the holding); a set has two to eight columns. Every row has its ⋯, the same menu on right-click and the Menu key: Open holding, Show lots, What if I sell…, Classify…, Record price…, Ask about this…, Copy. | Builder's choice under L70. The web: `components/HoldingsTable.tsx`, `lib/holdingColumns.tsx`, `pages/Investments.tsx` (its view in `localStorage`, `purser.investments.view`; no sorting; carets for opening) |
| L95 | Position forms and lot import in the side sheet (findings I8, I9, I11). The forms are the web's, with its fields: Add position (symbol, type, quantity, as of, cost basis), Set quantity (quantity, as of, cost basis, with today's basis in its help), Record buy (shares, price, fees, trade date, "Paid with cash in this account", and "This purchase is lot…" when the broker's lot list holds a lot of that day), Record split (new for old, effective date, cash in lieu, and its lots when cash is typed), and Close… behind a question. Record sale (shares, price, fees, trade date, settlement date, which shares, "Proceeds to this account's cash"), Record vest (shares received, units vested, withheld for tax, price at vest, vest date, plan, broker's lot reference), Transfer shares out (shares, date, which shares), Rename… and Reopen… (behind a question) are Linux-only forms the web has none of, kept under L66 ("if the api allows it, then the client should be able to do it") with their fields in words: "Which shares" is the account's default or first in, last in, highest cost first, where the earlier forms took typed lot allocations, cash transaction IDs and "Override duplicate (POST)". Every position form is offered only on an open account whose holdings are entered in Purser, from Edit positions, the holding's positions and the account's Positions tab, which lists closed positions too so that Reopen… stays in reach. An event's Reverse… (Events, from the holding's ⋯) asks first. Import lots is the web's dialog in the sheet: the file from the desktop's chooser with its name shown, Dates (Detect, MM/DD/YYYY, DD/MM/YYYY), As of, Some lots only; when the server cannot find a column, each field is a choice of the file's own headers, the ones it found chosen, with One symbol for a file without one (the holding it was opened from offered); the mapping is kept per account in `lot-import.json`; the preview counts each holding's lots added, closed, updated, unchanged and refused, then Import or Import the rest. Ask about the focused holding row, lot or account sends that item (§6); a holding with an agent request about it in the last week shows its pin. | Builder's choice under L70; the Linux-only forms under L66. The web: `pages/Positions.tsx` (no sale, vest, transfer, rename or reopen form), `components/LotImportDialog.tsx` (its mapping in `localStorage`, `purser.lotImport`), `components/HoldingsTable.tsx`'s pins |
| L96 | Tax is one page (design P6, findings I4; the web's `Tax.tsx`, `NotSold.tsx`): the year as one segmented control from the read's `years`, What if I sell… and Export ⟨year⟩ sales… in its toolbar (the export's save dialog, Form 8949 column order in its tooltip); the web's four figures with their lines (Sold in ⟨year⟩, Not sold yet, Dividends and interest in ⟨year⟩, Losses you could use) where the drawing had three, since the web shows four; "Left out: …"; Turning long-term soon, Not sold yet and Sold in ⟨year⟩ as `kit::table`s. Not sold yet switches By holding / By lot / Losses only; a holding opens to its lots in place (→ and ←, or its ▸), with its shares outside every lot and "Every lot of …" past 200; a holding without lots says "No lots" in the row with Import lots… beside it; a row's ⋯ (Enter, the Menu key) holds Ask ⟨agent⟩ about this, Open ⟨symbol⟩, What if I sell… and Import lots…; the Total row and "Not in the totals: …" as the web. Sold lists every sale with "average cost" under an average-cost basis, the wash-sale column only when the broker sent one, a total row per term, each feed account's lots date with Import lots…, and the web's sentence when the year has none. Summary, Sold, Not sold, Losses only and Choose year… no longer exist as separate views; the Linux note "File from your broker's records" gave way to the web's "Purser estimates no tax. File from your broker's 1099-B." The web has no income table, so Income stays a figure | Builder's choice under L70. The web: `Tax.tsx` (tiles, year chips, What if I sell…, Export CSV, TurningLong, SoldCard), `NotSold.tsx` (the views, HoldingRow, HoldingLots, excludedLine) |
| L97 | What if I sell is a side sheet (findings I3; the web's `SellEstimate.tsx`, a dialog): from the Tax toolbar a searchable choice of the holdings that can be estimated, with those that cannot listed under it with why and Import lots…; from a holding's menu (Tax, Holdings, lots) the sheet names its holding in its title. Shares starts at the shares in lots; Which shares is a choice in the web's words (First bought, Highest cost, Last bought, Choose lots…), starting at the account's method; Choose lots… lists the open lots (and the shares not in a lot) with a shares box each. The answer is read again 300 ms after typing pauses, as the web, and shows Proceeds (at the price a share), Cost basis (the read's, which the web's dialog leaves out), the short- and long-term gain, the web's notes and the lots it uses ("21 of 21", the term). Nothing is saved, so the sheet has no Save: its footer has the web's "An estimate at the latest price…" line, "Ask ⟨agent⟩ about this sale" once an answer is shown, and Close (Esc). The currency is the holding's account's | Builder's choice under L70. The web: `SellEstimate.tsx` (holding chips, Shares, Which shares segmented, ChooseLots, Result, Ask … about this sale) |
| L98 | Performance and Allocation (findings I5, I7; the web's `Performance.tsx`, `Allocation.tsx`, `ClassifyDialog.tsx`, `TargetDialog.tsx`). Performance: the period as one segmented control with Custom (a toggle chip) and its two date fields, the dates the answer covers; Compare with as chips with × and "+ Add" opening a menu of the configured benchmarks and Your target mix (two at most); the web's three figures (Your gain, Your return, the first benchmark or Against the market); a benchmark without figures in a sentence ("S&P 500 (SPY): no market-data provider.") with Settings › Market data for an administrator, the target mix's notes as the web; where the change came from as a table whose bars are a waterfall of the server's steps and whose total row is the value at the end; who did the work as a table with the breakdown switch and the scope's Total. The daily detail list is gone: the chart's day card and arrow keys give each day. The uncategorized line, which the web lacks, stays as one line. Allocation: the period and an As of date field; the mix bar, the target bar with "Target · set by you / your agent", Edit target… or Set a target… (today only); the classes as a table with target and drift, each opening to its holdings (a link to the holding, "N% of it", From: set by you, Classify…); "$X (Y%) is unclassified" with Classify ⟨symbol⟩… for the six largest, "N more" and Have ⟨agent⟩ classify them (a change request with each fund, the web's words); where each class sits by tax type or account group; the mix over time as one stacked chart of the server's `bar_share`, its day card each class's value and share, below the mix rather than a separate view. Classify and the target are side sheets: Classify has the web's All US stocks / international stocks / bonds / cash (each saves at once) and A blend…; both have the eight classes with a running total ("98.5%, not 100%" in the warning colour), the stored mix filled in, Save and Clear (Clear target) | Builder's choice under L70. The web: `Performance.tsx` (PeriodControls, BenchmarkChips, Tiles, TargetMixNote, Steps, BreakdownCard), `Allocation.tsx` (MixCard, UnclassifiedCard, LocationGrid, MixOverTime), `AssetMixChart.tsx`, `ClassifyDialog.tsx`, `TargetDialog.tsx` |
| L99 | The list filters (`kit::filters`, issue #81, findings P2, T3; amends L75's Custom dates and Accounts chips). Accounts is a button ("Accounts", "Accounts · 2 left out") that opens one list of the accounts with a checkbox each, grouped as the sidebar groups them, closed ones marked "(closed)", under a switch between All except (every account counts but the unchecked, new ones too) and Only these (only the checked count); switching keeps what is checked. Account types are behind Whole types…, with a switch of their own. What is applied shows beside the button as chips that remove it ("Without Mortgage ✕", "Only Checking and Savings ✕", "Without loan accounts ✕"); Reset clears it. The server's four parameters stay the model; a link carrying both an inclusion and an exclusion of the same kind opens as the smaller Only these list. Dates are a button ("Any date", or the range in words) whose panel has the page's presets and two date fields; Spending's is Custom dates beside its five periods, its fields start from the period shown, and a month's bar shows as its range. Spending draws the page header (its period and comparison are the header's fact) and Back restores its period, filters, open categories and focused row | Builder's choice under L70. The web: `PostingAccountFilters.tsx` (Account filters: a popover with Include and Exclude checkboxes per account and type, "Limit to selected"), `lib/postingAccounts.ts`; the review's drawing P7 |
| L100 | Budgets as one table (issue #81, findings U1–U7, drawing P4; replaces the chart, "Budget and actual" and "Targets"). Header: the budget as a choice with its Active or Archived pill, Show archived, Manage (Rename…, Copy…, Make active, Archive… or Restore, Delete…; on the active budget Delete is shown switched off with the web's reason under it), New budget (`n`). The period: Month or Year, ‹ and › around "December 2026" (`[` and `]`), This month or This year when another is shown, "Started October 2026 · notes". The web's figures: Spent, Income (with income lines), Scheduled bills to come (when paced), Left to spend or Over budget in the negative colour with "$X a day for N days". The table: Spending, Income and Yearly lines groups; lines in category-tree order, children indented, "Everything else in Dining" with its figures, the totals; per line its state pill and notes ("Counts from March 2026 only"), period ("· seasonal"), budget, actual, the budget bar (`charts::draw::budget_bar`, from the chart read), left (with "a day") and year to date; columns give way by the table's own width (Period below 60 rem, the bar and Year to date below 52). The amount is edited in its cell: Enter or a click on it opens the field, Enter saves and moves down (an unchanged amount writes nothing), Esc cancels; the row's ⋯, a right-click or the Menu key: Ask {agent} about this, Edit amount, {Month} only…, Set amounts by month…, Use one amount every month, Remove… (a yearly line: Remove from {year}… and Remove from {next year}…, the web's From next year). Changes apply from is a segmented control (this period or the budget's start) with the web's sentence; Add a category… opens the sheet. New budget (spending history with editable suggestions, a copy of another budget starting when it did, or blank; the month it starts is a choice of months), Rename (Rename and restore when an archived budget's name was taken), This month only and Set amounts by month are sheets; Archive, Delete and Remove ask first in the web's words. The spending outside the budget stays a card under the table; Refresh goes (the page is live and re-reads after its own writes); Back restores the budget, period, view and focused row | Builder's choice under L70. The web: `pages/Budgets.tsx`, `budgets/LinesTable.tsx` (an amount is a button that edits in its cell, the ⌄ expander holds seasonal amounts and removal), `budgets/NewBudgetPanel.tsx`; "This month only" is the app's earlier single-month edit, kept (it writes the web's own batch: a version and its restoration) |
| L101 | Bills & income polish (findings B2, B3): a schedule's status is a state pill in its colour ("Active", "Paused", "Ended"); a recently matched occurrence has the same certainty disclosure as the upcoming ones, so its original estimate shows beside the actual and their difference; a recorded statement's balance is on its badge ("statement · closed Dec 3, 2026 · balance $512.00", where the web keeps it in a hover); a category cut short by its column has its whole name as a tooltip (and in the row's spoken name). The page draws the page header (Show status as its fact, Detect now beside New scheduled transaction) and Back restores the status shown and the focused row | Builder's choice under L70. The web: `pages/Schedules.tsx` (`Badge`, `OccurrenceCertainty` on matched occurrences, the statement badge's `Hint`) |
| L102 | Settings (review findings G1, G12; design P5). Settings is a split view: the list of sections stays at the left of every section, each with its state in the web's words ("1 bank needs a new login", "AI off", "3 symbols, prices current", "5 tokens · last used 2 minutes ago"), grouped as the web groups them (Your finances: Connections, Categories, Rules, Market data; Agents: Agents & API; You: Your account; Administration: General, Users, Security, Audit log); the chosen section is beside it, its header naming it and what it is for, its tabs under the header (Categories, AI categorization; Categorize, Rename, Transfers; Tokens, Signed-in devices, Events, Ask me before, UI integration), each tab its own route as the web's are its own addresses. Settings itself is the overview: every section with what it is for and its state, as the web's. "Finish setting up" leads the list only while setup has steps open. A member sees only what a member may open; sent to an administrator's section (the palette), they read "Users is managed by an administrator. Ask an admin of this Purser to change it." and nothing of it is read. The list is a list (j/k, the arrows, Home/End, Enter), not buttons. In a page narrower than 46 rem (the page as drawn, less the sidebar and a docked agent panel) the list and the section take turns, as GNOME's and KDE's split views collapse: Settings shows the overview; a section shows alone, with "Settings" as its breadcrumb. The web keeps its section list beside the overview as well; here the overview is the list, so it is not shown twice | Builder's choice under L70; the web's `pages/settings/Layout.tsx` (sections, groups, tabs, the member's notice) and `Overview.tsx` (the states) |
| L103 | Connections (review findings G4, G5; design P5). Each provider (SimpleFIN, then Plaid where the server has it on, else "Coming soon") lists its connections as a table: the connection with its banks, its state in a pill ("Current", "1 bank needs a new login", "Removed"), Last synced ("Today 6:30 AM · 3 hours ago"), how many accounts it feeds, Sync now (the `SyncNow` command on the focused connection) and a "⋯" menu: Discovered accounts (reads them again and moves to the banks table), Fetch older history… (asks first with the web's description and how far back it has fetched), Re-fetch a date range… (the sheet: From and To as date fields, the accounts as toggle chips, none meaning all), Balance comparison… (the sheet: each compared account with its basis choice, saved as it changes, as the web), Remove connection… (asks first, naming the accounts that become manual and, for SimpleFIN, that the access stays valid at SimpleFIN Bridge until revoked there). Under the table, in the web's words: access refused, a bank to sign in to again, a bank's error, what the provider reported with the latest sync, an outage repair, and every action's result (Sync now's summary, "Fetched 2 windows back to Jun 1, 2026 — 40 imported.", the re-fetch's counts, "Connection removed. …"). The connection's banks and accounts are one table grouped by bank (a pill per bank: Needs login, Error, OK); a bank account not in Purser yet shows what the server proposes ("Add as Rewards Visa · Credit card") and Add maps it so in one press; its menu has Map… (the sheet, starting from the proposal; an existing account is named, never a ledger path) and Ignore; an ignored one has Track again. The web's "Maintenance and schedule" disclosure is gone: its actions are the row's menu, and the sync schedule is a settings line with Change… (the sheet takes a clock time typed as "6:30 AM" or "18:30"). "Add a connection…" is the page's main action (`n`, Ctrl+N), an administrator's. The web's "Replace feed" is mapping onto an account that already has a feed ("replaces its current feed" in Map to), not a menu item of its own | Builder's choice under L70; the web's `pages/settings/Connections.tsx`, `FeedStatus.tsx`, `Plaid.tsx`, `wizard/MapFeedAccountForm.tsx` |
| L104 | General, Categories, Rules, AI categorization and Market data (review findings G8, G9, G10, I12). A setting the web edits on a card with its own Save is a settings line: its name, the web's help, its value in words ("Match on its own when certain · Transfers up to 5 days apart · Manual entries within 5 days", "Count uncategorized transactions from the last 90 days", "Tiingo (end-of-day) · key set · stale after 7 days") and Change…, which opens the side sheet with the fields and the longer help; Enter or `e` on the focused line opens it too, and "Saved." shows under the line. General adds "Use this computer's time zone (…)" in the time zone sheet, where the zone is a searchable choice of the zones this computer knows, and has the Needs attention window (1 to 3650 days). Categories is an indented tree (→ and ← open and close a group, as every tree), each root's type as a pill, the classifier's description under each name, a row menu (Edit…, Add group… or Add category…, Delete… asking "Delete Food › Coffee? Only possible while unused."); the path is on the Edit sheet, not on every row. Rules has a tab per kind with its live rules' count, what the kind does, a table whose rows are the rule in words (When, then "→ category Coffee") with its facts under them ("Priority 100 · Applied 3 times · last on Dec 19, 2026"), so the words keep the room in a narrow page, and a state pill, a row menu (Pause or Resume, As stored, Show its links, Edit… for a transfer rule, Delete…) with a draft's Activate kept as a button, and deleted rules behind a disclosure; the transfer editor is the sheet with the web's hints, and a change or an activation that links pairs now asks first with the web's words, its button "Link 3 pairs and activate". AI categorization is three lines (the provider with where the data goes, the daily limit with how long the waiting transactions take, the minimum confidence); the provider sheet says what Purser sends and to whom, and how many transactions will leave and how fast, before Save. Market data: the providers as lines (each provider's coverage and terms in its choice's help, key tests in the sheet; a new key is tested before it is saved), benchmarks and class ETFs as lines (Restore defaults in the class ETF sheet), the price job's last run with Fetch now and its result in words, the prices as a table (symbol, source, price, as of, a Stale pill) and the symbol settings as a table with Edit… and Remove in its row menu | Builder's choice under L70; the web's `pages/settings/General.tsx`, `AttentionWindow.tsx`, `Categories.tsx`, `Rules.tsx`, `AiCategorization.tsx`, `MarketData.tsx` |
| L105 | Users, API tokens, Signed-in devices and Your account (review findings G6, G7, G9; the web's `Users.tsx`, `Tokens.tsx`, `SignedInDevices.tsx`, `ChangePassword.tsx`, `ConnectDevice.tsx`, `wizard/ClientInstructions.tsx`). Each list is a table with times in words (Created "Dec 24, 2026", Last used "5 minutes ago", "Never") and a row menu (its ⋯, a right-click, Enter, the Menu key, Shift+F10) holding the web's row actions and Copy: a user's Change password… (your own row) or Reset password…, and Unlink SSO…; a token's Replace credential… and Revoke…; a device's Rename… (`e`) and Sign out…. Role and sign-in show as pills ("Administrator", "Password", "Code not used yet", whose hint says until when). Add user… and Create API token… are each page's main action (`n`) and open the side sheet: a token's expiry is a choice (Never, 30 days, 90 days, 1 year), its scopes are check boxes with the web's explanation of each, its integration identity a list (New integration, Replace credential for …). A new token and a one-time code are shown once, on the page, with Copy and Done; under a new token, the web's ready-to-paste setup for Claude Code, Claude Desktop, Codex, Gemini, OpenClaw and Other, as tabs, with the server's MCP address filled in, and the MCP address with Copy above the token list. Connect a device sits under the device list as on the web: the link as a QR code drawn in the app (the `qrcode` crate, no network, black on white in every theme as phone cameras read best), the link with Copy, and the web's words on the address and fingerprint. Your account shows "You sign in through SSO, so you have no Purser password to change." in place of Change password for a person without a password. Changing your password signs this app out, as the server ends every sign-in and only a browser gets a new one | Builder's choice under L70. The web: the pages named; the web's forms sit inline on the page and its Revoke and Reset use `confirm()` |
| L106 | Events, Ask me before, UI integration, Security and the Audit log (review findings G8, G13; the web's `Events.tsx`, `EventSubscriptions.tsx`, `AdminWebhooks.tsx`, `AskBefore.tsx`, `AgentUiIntegration.tsx`, `Reachability.tsx`, `Security.tsx`, `AuditLog.tsx`). Events opens with the web's introduction; the receivers agents asked for, the agents' subscriptions and the webhooks are tables with row menus (Allow and Dismiss; End subscription…; Edit…, Send test, Show deliveries, Turn off or Turn on, Copy); a webhook's row carries the web's facts line (signed, sends a header, corrections) and its problems; Add webhook… is the page's main action, Add for OpenClaw…, Run delivery cycle… and Event history… stand beside the list. The webhook form is in the sheet with the web's help for every field, Direction as a segmented choice (Either, Money in, Money out), the events as check boxes with their 30-day counts, and for OpenClaw the web's warning that each event sent starts an agent turn the model provider charges for; a new host waits for the credential again, as the web's form does. Ask me before and UI integration are settings pages: their few settings show in place with Save and "Saved." (a form that adds or changes one item of a list is in the sheet); UI integration adds the web's preview of the agent group and "Last heard from …, with the token …" with Show connect steps. Security leads with how Purser is reached: the web's sentences for each reach and problem, Copy beside the MCP address and beside each block of lines to paste (FORWARDED_ALLOW_IPS), the guides opened in the browser; each settings group is a list of label and value with Change… (the sheet) and Restore default… (a confirmation). The audit log's views are tabs, its period three buttons, its other filters in the sheet (From and Through as date fields covering whole days in the desktop's time zone, the integrator, account, data type, outcome and privacy as lists, the IDs as text), the filters in force as chips with their Clear; entries are a table (When, Who, What, Data, Outcome) whose row opens the entry's details in the side sheet with its related links | Builder's choice under L70. The web: the pages named; the web shows the audit filters inline with `datetime-local` inputs and the webhook form below its list |
| L107 | Import and Connect (review findings M1–M5, C1, C2; the web's `pages/import/*`). A file dropped anywhere on the Import page is the file to import, beside Choose a file…; "Moving from Quicken for Mac? Here is how to find the data file" opens the web's steps in place. A refused file reads in the web's sentence for its case (Quicken still has this file open, not a Quicken data file, damaged, too large, an unsupported version, the size limit) with the server's text behind Show details. Accounts is a table grouped as the web groups it (Needs you, Will be created, Matches an account you have, Left out) with a filter and Needs you / All; each row shows the file account's type, its span of history, its row count, why it needs you, where it goes and a Bank feed pill; a row's Options… opens the sheet for the new account's name and type, its cutoff (a date field), its old uncleared rows and the amounts' sign. Categories show their lines and total and where the file's own category lands. The review shows the web's numbers and lines, the overlap warning ("Read this first: … may get some months twice") with its one-press "Import only what is older than …", which sets those accounts' cutoff and counts again, and Import N transactions. The result says what landed, the table "Checked against Quicken" (matches, differs with where and by how much, left open and why) and What to do next. Connect's first screen names `purser admin connect-link` for a new server and offers a `purser://connect` link found on the clipboard (read on this computer, only while that screen shows); while the browser sign-in is pending, Open the browser again and Copy sign-in link stand beside Cancel | Builder's choice under L70. The web: `FileStep.tsx`, `AccountsStep.tsx`, `CategoriesStep.tsx`, `InvestmentsStep.tsx`, `ReviewStep.tsx`, `ResultStep.tsx`, `model.ts` (`fileProblem`, `accountNeed`); the web edits each account's options inline in its row |
| L108 | (Amended by L118 and L119: a match card has the lines the bank row is recorded with, and no "Confirm settles it."; and by L133: the bank text is offered after the match, not remembered before it.) Needs attention on the kit (issue #81, findings N1–N6): the page header (Back and Forward, the title, its line, Bills & income as a link); the type chips on one row per level, problems and decisions first with All, then Recommendations and Done for you each behind its title, a problem type's chip carrying the warning dot; a late bill, an unmatched entry and an account to review are one compact row of facts (the name, then the account, amount, date and days late in one line) with the actions at its end as buttons of one kind, wrapping under the facts in a narrow window, the numbered keys kept (L33); a late bill's or an entry's name and Enter open its own row in its account's register (the web's `billPath`); Open in register opens the account's rows that need review on Transactions (account and needs-review filters: the account page takes no filter from a link), Show them opens Transactions searched as the summary says, Details and the Inspect links (in the web's words for each kind) open the rows on Selected transactions, and Remember this bank text opens the schedule's form on Bills & income with its payee rule set to contain the bank's text (once, as the web drops `payee_text`); suggestion cards name accounts and categories, never ledger paths; a match card says what Confirm match makes of the bank row ("Confirm match: pays the scheduled PowerCo, category Utilities › Electric & gas. Confirm settles it.") as a line on the card, where the web shows it in a hover card on the button; Edit first, Edit & accept and Edit… are the side sheet over the page with the web's recurrence control (Every month on a day, Every week, 2 or 4 weeks on a weekday, or a custom rule), the date field and a searchable category choice; the cards' buttons follow the web's order (the decision, Edit, the rest, then Evidence and the links); read and write failures are sentences, the server's text in the log; Back and Forward restore the type, account, order, focused card and scroll position | Builder's choice under L70. The web: `pages/NeedsAttention.tsx`, `components/AttentionTypes.tsx` (`LateBillsList`, `ReviewAccountLinks`, `UncategorizedOther`), `LateBillActions.tsx` (`billPath`, the More menu), `SuggestionCard.tsx` (`MatchPreview` in a `DetailCard`, `RecurrenceInput`, `CategorySelect`, `rememberedBankText`) |
| L109 | The agent panel and Ask (findings R1–R3): an About chip of a sent message opens what it names (its row, account, schedule, holding or page, the web's `targetPath`); the items in Show what changed open their items, each record lists its changes as a Field / Before / After table and a transaction's has Transaction history (its row in the register; the History is one key away in the row's menu, where the web opens the row's History at once); a lot reference opens its holding; transaction references say payee, amount and date ("Spotify · -$11.99 · Nov 24, 2026") from each row's own read, since the server names a transaction reference by its payee alone, and every label writes its days and amounts through `kit::values`; a suggested change wraps onto more lines instead of being cut off; Ask keeps what was typed until it is sent or the person asks from another page, and + add another item goes back to pick mode with the request's mode, items and words kept (the next item picked joins them; Esc goes back to the request); the connect steps offer an administrator Create a token… (a link to Settings › API tokens) and Not now, which asks "Hide the agent tools for everyone? You can turn them back on in Settings." and then turns the agent tools off (`PUT /config`); anyone else reads "Ask a Purser admin to create a token for your agent." Amends L39 | Builder's choice under L70. The web: `agent-ui/AgentChip.tsx` (`AnchorChips`, `targetPath`, `referenceLabel`), `ShowWhatChanged.tsx`, `AskPopover.tsx` and `AgentProvider.tsx` (the retained draft, `addItem`), `ConnectSteps.tsx` |
| L110 | The agent bar stays on one row (issue #32, finding S7): measured in the UI font against the page column's width, it says everything where it fits, else the tools read Ask, Change… and About this page, then the status word beside the agent's name goes (the badge still counts new answers); each tool's accessible name and tooltip keep the whole command ("Have Ledger Helper change…, c"). At 1,000 px the bar is one row with Hide panel; nothing moves into a menu, since the shorter labels fit | Builder's choice under L70. The web's bar (`agent-ui/AgentBar.tsx`) wraps at phone width |
| L111 | Finishing the shared look (issue #81). The agent's pin is its icon on every row that shows it (Transactions, the account page, the Overview, Holdings), its words the tooltip and the spoken name. A recommendation's decisions are always whole in the Category cell: that column is 260 px wide on Transactions as on the account page (170 px in the compact row), the chip's words are cut first, and in a cell too narrow for both in words they are a check mark and a cross with their words as tooltip and spoken name. Every choice of one among a few is a segmented control: the chart ranges and Forecast on the Balance chart, the Performance chart's series (your own lines in one, the benchmarks in a second) and Money out / Money in in the forms. Table columns that must be read whole keep their width (the role and sign-in pills under Users, the row names of a loan's comparison), and where a narrow page leaves the rest no room the last columns go under the first: a user's name under the email and the sign-in under the role, a loan's interest and difference under the row's name. The Accounts list has the page header every page has. The date range's presets are left-aligned, as a menu. All keys' column of keys is as wide as its widest in the UI font | Builder's choice under L70, amending L98 for the series. The web: `TransactionPins.tsx` (the pin is an icon), `components/Segmented.tsx` for the Balance card's History and Forecast; its Users table and loan comparison scroll sideways where they do not fit |
| L112 | Words and order (issue #81). A suggestion's headline on Needs attention, which the server writes with plain amounts and dates ("1650.00", "2026-12-01"), shows them as every other value in the app (`attention::words::headline`); an upcoming event's certainty details name their source in words ("the schedule's repeat rule"), never the server's code. The palette's Go to starts with the pages, Accounts, "Search…" and the accounts; Settings' sections, which had pushed those below the entries in view, come last. A page kept for Back or Forward stops its live reads while it is out of sight and catches up when it is shown (amending L80), so a change made elsewhere reaches the open register within its second again. A list or chart that lands while the person is elsewhere on the page no longer announces its selected row, which a screen reader followed (§10) | Builder's choice under L70, amending L82's order. The web prints the server's headline (`SuggestionCard.tsx`) and the certainty's source code (`OccurrenceCertainty.tsx`) as they are, has no palette, and a page the person left holds no live reads |
| L113 | A device signed in without the person's role (issue #99). A sign-in made before the server asked about the role may not use it: the server refuses every administrator's read and write on that device with `browser_sign_in_required`. Every section says "This device signed in before it was allowed to use your account's permissions. Sign in again on this device and choose Allow." with **Sign in again…**, which asks first and signs this device out to the sign-in screen (also in the palette): General, Categories (the review setting) and AI categorization, Market data, Connections, Users, API tokens, Events, Ask me before, UI integration, Your account's password, Security, Audit log, Finish setting up, Import, an account's bank feed settings and the agent card's Hide agent tools. It replaces "Could not load …", "Ask an administrator", and the dashes or missing lines Market data, Connections and Categories showed. The server's own sentence points at the web app, which cannot change a sign-in that exists, so it is not shown. A member keeps the words about who manages a section. Also: a Settings section opened straight from the palette or after a reconnect reads its administrator's settings once the server has said who the person is (AI categorization stayed on "Loading …"), and a refusal with a code is read by its code everywhere, which Import's file problems and other refusals needed too | Builder's choice under L70; the source is the server's decision 420 (existing grants keep their limits until a new sign-in) |
| L115 | Tabs are cells on a line. Each tab is a padded cell; a hairline stands between two neighbours neither of which is chosen; one line runs under the row across the page, with the row's own control (Show chart) at its end; the chosen tab has a faint fill in the accent, rounded top corners, the accent's line under it and semibold words. Under the pointer a tab takes a fainter fill and the main text colour; the keyboard's tab has the focus ring, and its hint, where it has one, shows under it as it does under the pointer. Tabs that do not fit are never cut: the row shows the whole tabs there is room for, always with the chosen one or the one the keyboard is on, and "2 more ▾" lists the others (a brokerage account's bar scrolled, with a menu of every tab). Choosing a tab moves none of its neighbours. Where a theme's text would fall under 4.5:1 on the fill, the fill is fainter. A screen reader also hears each tab's place ("2 of 5") | Owner, 2026-12-24, on the pilot: "some of the tabs get too clustered together, making it hard to see how many tabs there are. ... I'd like to address this not just by spacing. Is there a better tab design you can research? I'm not in love with this one." The cells, lines, fill and weight are the style chosen that day from nine rendered in the Omarchy look. The tabs that do not fit, hover, focus and the place in the row: Builder's choice |
| L116 | A segmented control has a hairline between two segments neither of which is chosen (the kit's control, the forms' two-way choices and the chart's ranges); nothing else about it changes | Owner, 2026-12-24: the same words and the same choice as L115; the hairline was shown rendered beside the control without it |
| L117 | The Balance chart marks a scheduled day once, in the row under the date axis: the forecast line has no ring at it, at any window. The row's targets, the snapping, `[` and `]`, the pinned card, today's dot, the lowest or most-owed mark and the active point stay as in L49. The legend no longer says "N matches to confirm" or links to Needs attention: the match is on its register row and in Needs attention | The owner, 2026-12-24, on the web's account page (server decision 425): "1 match to confirm ... has no business being on the graph"; "the bubbles in the forecast should just be below the graph, not below and above" |
| L118 | A recommendation's preview ends with its figures: "Click to accept, edit or say no.", "Link transfer… links the two rows as one transfer.", "Match settles it; …" and Needs attention's "Confirm settles it." are gone. A person reads "match" where the app said a bank row "settles" an entry, in the web's words: the preview of an entry no schedule made ("Matches ⟨name⟩"), a saved transfer, a split entry's tags and card, Merge… and its panel, the schedule form's help, Settings' entry help and a transfer rule's links. An investment trade keeps its settlement date | The owner, 2026-12-24, on "Match settles it; Not this one leaves the row as it is." (server decision 425): "I have no idea what this means. I suggest removing it. We should look for phrases like this and try to avoid." |
| L119 | A recommended match previews the bank row as it will be recorded, from the server's `recorded_lines`, `recorded_category`, `expected_row_amount` and `asks_first`: "⟨schedule⟩ · scheduled ⟨date⟩", the figures Scheduled (or Expected), This deposit (or This payment) and Difference, "Recorded as" with the lines grouped, the line that takes the difference tinted with "difference −$5.22" and its scheduled amount struck through, a line added for it tinted with "added line", "asks you first", "Left to place", and "Total · this deposit"; one category is a Category row. The card is 360 px wide and a figure that does not fit goes under the others, whole, in a wide font. The spoken name says the same with amounts as the app speaks them ("minus $5.22"). Transactions opens the same previews, on hover and while the row holds the keyboard focus. On Needs attention the lines are drawn on the match card, above its buttons, where the web shows the preview in a hover card on Confirm match: the card's table already has the two amounts and their difference, so only "Recorded as" is added; one category is the line "Recorded as ⟨category⟩". A server that does not send the fields (2026.12.7) keeps the schedule's own lines or category, as before | The owner, 2026-12-24 (server decision 426): "we should be showing the user what the scheduled transaction split would look like, if applied to this match. Furthermore, we should explain how the difference will be handled. Not in a sentence, but show the difference in the split somehow applied." The lines on the card itself, the width and the wrapping: Builder's choice under L70, after L108 (what a button does is read without hovering) |
| L120 | Void… asks nothing but an optional note: the question, the field Note, and Void in the destructive colour, always enabled (Ctrl+Enter); the focus starts in the note. The request sends no reason. A voided row's category cell reads "Voided", with the note in its tooltip when there is one; the word is its own Tab stop, and the note shows under it while it holds the keyboard focus (L71) | The owner, 2026-12-24, on void reasons (server decision 427): "I'm leaning towards we dont need a reason code -- this is not somethign quicken does and I dont see any value in it." The side sheet and the destructive colour: Builder's choice under L70; the web's panel under the row has the same field and a destructive Void |
| L122 | The favorite star (issue #106). On an account's page a star right after the name adds the account to the household's favorites or removes it, with a click, `f`, or the palette's "Add to or remove from favorites"; "Add to favorites" and "Remove from favorites" are its tooltip and spoken name, with the key, and it is announced as pressed. It is on a hidden or closed account too. Where the server does not say whether an account is a favorite (2026.12.7) there is no star, the palette does not list the command and `f` says where it works; an account that is not a real one has no star either, since the server refuses it | The star, its place, its two looks and that favorites are the household's: owner, 2026-12-24, "household wide favorites. design approved." The key, the palette's name, the chosen fill behind the filled star and no star on an account that is not a real one: Builder's choice under L70. The web's star is a button beside the name (`AccountHeader.tsx`), without a key or a fill |
| L123 | Favorites first (issue #106). In the sidebar and the Accounts list a group's favorites, and an investment sub-group's, come before its other accounts, by name whatever the case; the rest keep the server's order, and counts and subtotals are as they were. A small filled star in the accent stands before each favorite's name. The palette, filters and every list an account is picked from keep their order and show no star. The Overview has no account groups to order (L43) | Owner, 2026-12-24: "I want the user to be able to tag an account as a favorite. It would then bring that account to the top of the account list for that category." The web orders its three lists the same way (`groupAccounts`); its third, the Overview's Accounts card, shows only where its sidebar does not |
| L124 | The app's icon is the web app's: the P in white on a tile of Purser's green (issue #107), in the launcher, the dock and the task switcher. The drawing is unchanged; its canvas has a margin of 2 of its 32 units on each side, so it is as large as the icons beside it | Owner, 2026-12-24, choosing among three directions: "I like C best". The margin: Builder's choice under L70 (the web's favicon fills its box, as favicons do) |
| L125 | A payee completes as it is typed (server #1591). Every field a person types a payee into lists the ledger's payees under it: Add transaction, the edit form of an entry and of a posted row, the scheduled transaction's form and a suggested schedule's Edit first. Fields that hold text to match (a rule's, a schedule's bank text) do not. The payees used in the form's account come first (the server's order). In Add transaction only, a payee taken from the list fills Category with the one last chosen for it there while the person has not chosen one; the filled category goes when the payee's text changes, and the person's own choice always stays. A server without the read (2026.12.7) leaves a plain text field | Built in every app: owner, 2026-12-24, "Same round, all three apps", and "I'd like the next release of Purser to have everything that the Mac client is going to need. So let's get that those items built now." The keys, the pause, the names alone (no count or date) and the filled category are the web's (server decision 435). Builder's choice under L70: `gpui-component`'s list under the field, as wide as the field; the payee moved to is announced as "Contoso Coffee, 1 of 5"; an account changed in the form asks again |
| L126 | A selection says what it adds up to (server #1590): `12 selected · -$418.20`, both figures for two currencies, and `2 not added` with "Void transactions and ones with no amount are not added." on hover and keyboard focus. It is in the selection bar of Transactions and Search, and first in the status line on a register, which said its count nowhere. The server counts and adds. Select All (Ctrl+A, or the button beside the count, `Select All 120`) takes every row the filters match, on every page: "All 120 selected"; Ctrl-click or Space takes one out. It is only to add rows up: Change category… and Inspect are not offered on it, Ask is about the focused row, and Copy copies it once the list has read every row, else says why not. A register's selection keeps its transactions when a row arrives above them, and a transaction that leaves the list leaves the selection. A server without the read (2026.12.7) shows the count alone | Built in every app: owner, 2026-12-24, "Same round, all three apps". The words, Select All as the filters and a selection that only adds up are the web's (server decision 436). Builder's choice under L70: no select mode and no checkboxes, since the app's lists already select as a desktop list does; the status line for a register; the count at once, with "Adding up…" for a first figure and the figure before it dimmed after that; "—" with the reason where the server could not add. The register's limit of 20 rows chosen one by one stays (L37); Select All is not bound by it |
| L127 | What is encrypted is a list (server #1598). On Settings, Security the server's phrases stand one a line under Encrypted in the database, each its own item to assistive technology, in the place of a fact's value; a server that sends none shows no line. The web's sentence on what else stays readable is not shown: the section's help says what does | Parity: the web lists them one a line, since 15 phrases joined by commas could not be read. Builder's choice under L70: the page's own fact row with the list as its value, in one column, so it lines up with the other facts and goes under its label in a narrow window |
| L128 | A scheduled transaction has one name (issue #122, server #1609). An occurrence's ⋯ menu, its panel, what the agent is asked about ("Scheduled item · Fitness · Dec 18, 2026") and the form's title ("Edit Fitness") use the name the row on Bills & income shows: the payee, else the category, else the account, and for a transfer "Transfer to …" or, from its other side, "Transfer from …". The stored name, which is the memo when there is one, shows nowhere on the page. A form opened from a link is named as the row of the schedule's own account | Parity: the web names both the same way (server decision 229; `Schedules.tsx`, `InstancesPanel` and `ScheduleForm`). The agent's label and the panel's name: Builder's choice under L70, one name for one thing |
| L129 | Mark paid posts a row as entered only when none of its accounts has a bank feed (issue #122, server #1609). On a transfer seen from an account with no feed whose other account has one, it lists the bank rows that may be the payment, from the server's own search, and links the one chosen; there is no Paid to press, since the bank's row would count the money twice. The sheet is titled Mark paid and its button is Mark paid, as the command the person chose; Find transfer keeps its own title and Link | Parity: the web lists the same rows (`RegisterRow.tsx`, `openPaid`; server decision 441). The title and the button: Builder's choice under L70, since the web's panel has neither |
| L130 | A refusal the server explains in a sentence is shown in that sentence, everywhere the app says why something failed ("One of this entry's accounts has a bank feed; find and link its payment instead."), with the first letter capital and a full stop. "The server refused this request." is only for a refusal without words. Three answers keep the app's own sentence because the server's text explains nothing: a route the server does not have, a permission named by its scope, and an error page from something between the app and the server (issue #111, #122) | Parity: the web shows the server's text as it is. The three exceptions: Builder's choice under L70, after §17.4 (an error says what to do) |
| L131 | The sidebar's foot is one row (issue #121): a quiet button as wide as the list's rows with a person icon, the signed-in e-mail address (cut with "…" where it does not fit, whole in its tooltip and spoken name, "Account, signed in as alex@example.com") and a mark that it opens a menu; "Account" where the server names nobody. Its menu opens above it (`kit::menu::At::Above`): Your account, About Purser, then Sign out after a line, in the command registry's words. The row is a tab stop: Enter or Space opens the menu, the list keys move, Enter chooses, Esc closes and the focus returns to the row; a second press on the row closes the menu; it is drawn chosen and announced expanded while open (L73). Sign out acts at once, as it did and as the palette's does, so it is not drawn in the negative colour, which is kept for what a confirmation guards (§17.4). Amends L81, which put three bordered buttons there (the address, About, Sign out) | One row with a menu in place of the three buttons: owner, 2026-12-24, shown the foot in a monospace font ("this looks a little off") and the proposal in words, "go with your recommendation". The icon, the mark, the menu's place, the keys, the spoken name and Sign out's colour (the proposal said the destructive colour): Builder's choice under L70. The web's foot is the address as a link to Your account, the appearance switch and Log out (`Sidebar.tsx`, `SessionBlock`); a GNOME or KDE app keeps About in a menu |
| L132 | A list of transactions sorts by its headers (server #1589): the register by Date, Payee, Category, Amount and Cleared (its ✓), Transactions and Search by those they show. A click sorts, a second reverses; first Date newest first, Payee and Category A to Z, Amount largest first, Cleared with what is not cleared first. The sorted header has an arrow (↑ ascending, ↓ descending) and says "Sort by Payee, sorted ascending". The server sorts and the list pages by offset; the app orders nothing. The list goes to its top row; the selection, its total and Select All stay, and rows selected before are still copied and asked about when the new order has not read them again. Balance is empty under any order but date, either way round. A row that moves to another page drops the held pages out of view, which are read again. The order stays through a change of filter and with Back and Forward, and in the address of Transactions; an account opened again starts newest first, and its kept rows (L56) are only ever the usual order's. A transaction opened from elsewhere that the list does not hold returns it to newest first, where its place can be found (`locate`). It is not a filter: no chip and nothing to clear. The agent hears of it with the view's filters, as from the web. With a server that does not sort (its list sends no `next_cursor`, which came in the same release) the headers are plain words. Not sortable, because each shows a chosen or newest few rows and not the ledger's list: the Overview's Recent, Selected transactions, a rule's matching rows, the evidence tables of Needs attention | Owner, 2026-12-24, on sortable headers, payee completion and selection totals: "Same round, all three apps". What the headers do, their first directions and the empty Balance are the round's design; the rest is the builder's choice under L70 |
| L133 | The scheduled transaction's form is three groups with nothing folded away (server #1622; the Bills & income row in §5 lists them). The sheet is wider than the kit's 440 pixels where the page has room for its list beside it (at most 640, the list keeping 680), so the split's three columns and the preview's four stay whole; at the kit's width the preview's verdict goes under the bank text. The preview follows the form as it is typed (300 ms after typing pauses), the amounts a criterion takes come from the server as figures, and a figure still being typed is left out of the question rather than refused. Its figures are in the account's currency. A server of the release before the list of bank texts has no preview, so none is shown, and its one text is read and sent in that release's field. A match by hand whose bank text the schedule did not take offers that text in a field, to be cut to what stays the same, with Add and No thanks: on the match's card, under the late bills after Find payment, and above the register or Transactions after Match, Mark paid or a link there (Search opens a row's register, so nothing is matched from it). Away from its schedule's own card the label names the schedule ("Also match this bank text for ⟨name⟩ next time"). Only another match replaces a standing offer; a refusal whose field has gone is said on the page. Enter, Up and Down in the field are the field's, not the list's. It replaces the "Remember this bank text" link of server decision 397, which opened the form before anything was matched. A letter typed in a field inside a list is text, not the list's `j` or `k` | Parity: the web's form has the same groups, labels and words, and the same offer (`ScheduleForm.tsx`; the server issue carries the design). The sheet's width, where the verdict goes, the preview as a table with its own Tab stop, and where the offer stands: Builder's choice under L70 |

## 14a. Needs attention (issue #10)

The web page (server main, `pages/NeedsAttention.tsx` and the components it draws with) is the
reference. The summary (`GET /attention/summary`) names the types, their words, levels and
counts; the page shows the types with something in them (and those shown before, so a decided
card keeps its Undo), problems and decisions first, then Recommendations and Done for you under
their level's title. The page subscribes to every read it shows (`/live`); a write made here
reads them again at once, and the unfiltered summary sets the sidebar's count. A late bill, an
unmatched entry and an account to review are compact rows (facts, then buttons of one kind);
suggestion cards name accounts and categories from `GET /accounts` and `GET /categories`, never
by ledger path; a match card shows the lines, or the one category, its bank row is recorded with,
from `GET /matching/proposed` (L119).

**Parity checklist** (every control of the web page; keys per L33, additions per L66):

| Web control | Here |
|---|---|
| Type chips by level (All, each type with its count; quiet levels titled) | Toggle chips, one row per level behind its title; a problem type's chip carries the warning dot (L108) |
| Account select, Suggestion order select (shown with suggestion cards) | Selects |
| Bills & income (header link) | Button |
| Retry attention checks; a type's Retry; Retry suggestions | Buttons |
| Dismiss all (Recommended scheduled transactions, Category rules) with its confirmation | Button and panel |
| Late bill: Find payment / deposit / transfer (list, Search more dates, compare, Link this …, Back to the list, Cancel) | Button and panel |
| Late bill: Mark paid / received, Record transfer (amount, date) | Button and panel with fields |
| Late bill: Change expected date (Today, Tomorrow, In one week, Choose date) | Button and panel |
| Late bill: More → Skip this payment / Cancel planned payment (Keep it), Edit schedule, Remind me tomorrow | Buttons (L33); Edit schedule opens the schedule's form on Bills & income (L35) |
| Late bill name, Edit entry | Enter or a click on the name (a link) / button: the row itself in its account's register (L108) |
| Unmatched entry: Find transaction, Edit entry | Button and panel; button |
| What an action did, what settled a row meanwhile; Dismiss | Lines under the type's heading; button |
| Payment variation: Confirm, Not this one, Undo, Pick the right one; Within N% / Any amount / No thanks; Update the schedule / No thanks; Confirm N with small differences | Buttons, panel |
| Possible transfer: Link as transfer… (Link these automatically, Also link the earlier ones), Snooze 30d, Reject → Not a transfer / Cancel | Buttons, panel with checkboxes |
| Split entry match: Match to the split entry…, Snooze 30d, Not this one | Buttons, panel |
| Split entries to merge: Review (ticks, totals, Preview, Merge, link option), Cancel | Button, panel with checkboxes |
| Recommended schedule: evidence, Create scheduled transaction, Snooze 30d, Reject → Reject this one / Never for this payee / Cancel | Buttons, panel |
| Category rules (split, trade rule): Split like this / Create draft rule → Activate / Leave as draft, evidence, Snooze 30d, Reject → … | Buttons, panel |
| Bank sign change: Acknowledge | Button |
| Uncategorized, Reconciliation adjustments: Open in register (per account) | Link: the account's rows that need review, on Transactions (L108) |
| Other uncategorized transactions: Show them, Snooze 30d, Don't show this again, Undo | Show them a link (Transactions, searched as the summary says); buttons |
| Payment variation's Confirm match preview (a hover card on the button) | On the card itself: "Recorded as" and the lines, the difference placed, or the one category (L119) |
| A confirmed or hand-made match whose bank text its schedule did not take: Also match this bank text next time | The text in a field on the match's card, or under the list's heading after Find payment, with Add and No thanks; Enter in the field adds it. Under the heading its label names the schedule (L133) |
| Confirmed automatically: Send to review, Undo | Buttons |
| Bank connections, Rules to closed accounts | Repair in Connections and Rules |
| Edit first, Edit & accept, Edit…; Inspect…, Details; Repair in Connections, Rules, feed settings, Adjust… | The side sheet (the recurrence control, the date field, a searchable category choice; L108), links to Selected transactions in the web's words, and direct links to Connections, rules and account feed settings |

## 15. Not in this app

- A cross-platform UI shared with other Purser apps.
- Several servers in one install (beta).
- Desktop notifications (beta).
- Any AI inside the app; the person's own agent answers.
- Telemetry or crash reporting.

## 16. App structure (for contributors)

Two crates: `app/` (package and binary `purser-desktop`; `app/src/lib.rs` has the module map) and
`release/` (`purser-release`: the app id, the CalVer and the server-version window, the "Copy logs"
text; no dependencies, shared with the packaging tests). The pieces every page builds on:

| Piece | Where | What it gives a page |
|---|---|---|
| Theme tokens | `theme.rs` (tokens, sources, contrast), `appearance.rs` (the `Appearance` global) | `appearance::tokens(cx)` while rendering; never a colour literal. Desktop changes redraw every window. `gpui-component` widgets get the same tokens |
| Command registry | `commands.rs` | One `Spec` per action: shared name, keys, key context, palette or not, pointer path, help. Keymap, palette, `?` list, status line hints and `aria-keyshortcuts` all read it |
| Key contexts | `commands.rs` | `Shell` (whole window), `Shell && !Input` (single-letter keys never fire while typing), `List` (j/k, arrows, Home/End, Enter), `Input` (text fields: always `gpui-component` inputs) |
| Navigation | `nav.rs` (`Route`, `SETTINGS_SECTIONS`), `shell::navigate`, `shell/history.rs` | Routes exist only for pages in the app (L9). Pages call `shell::navigate(route, …)`. Back and Forward (L80): the nearest page each way is kept alive; further pages are opened again from their route and handed the view `Page::save_view` saved, through `Page::restore_view`. A sign-in change clears the history (L67) |
| Page header and notices | `kit/page_header.rs`, `kit/notice.rs` | `PageHeader::new(title).crumb(…).fact(…).menu(…).action(…)`: Back and Forward, where you are, facts, menu, main action (§17.4); a page that draws it returns true from `Page::draws_header`, else the shell draws Back and Forward above it. `Notice::success/error(…).details(…).action(…)`, and `notice::error_sentence(&NetError)` for a failed request's sentence and its raw text (L81) |
| Settings layout | `pages/settings.rs` (`SettingsPage`, `Store`, `header`, `tabs`, `SECTIONS`) | Every Settings route opens in the layout (`pages::open`), which builds the section's page with `pages::open_page` and draws the section list beside it (L102). A section page draws `settings::header(section, window)` (add its main action with `.action`) and `settings::tabs(section, counts, cx)` at its top and returns true from `Page::draws_header`; for one that does not, the layout draws both. `settings::is_admin(cx)` says whether the person is an administrator; `settings::lines` draws a section's settings lines (L104), `settings::send` sends a section's write and hands its answer back in the window, `settings::anchored` and `settings::below` open a row's menu under its "⋯". The sections' pages: `pages/connections/` (Connections, `general.rs`, `market.rs`, `inventory.rs` the feeds in words), `pages/rules/` (Categories, Rules, `ai.rs`) |
| Pages | `pages/mod.rs` (`Page` trait, `open`), `pages/search.rs` (Search every account; its read and words in `search.rs`), `pages/register_row.rs` (a register row's cells, shared by the register and the search results), `pages/columns.rs` (column widths measured from the UI font, L52, and the `row_cells` layout probe), `pages/overview.rs` (the Overview; its reads and words in `overview/`), `pages/account/` (the account page and register), `pages/accounts.rs` (the Accounts list; its data in `accounts.rs`), `pages/bills/`, `pages/sync_now.rs` (Sync now for the Overview and the Accounts list) | The page area; `pages/mod.rs` lists the steps to add or build a page. `Page::run_command` takes a page command the shell received while the focus was outside the page (`/` searches the register, `n`, Sync now) |
| Register | `register/` (UI-free: `wire` reads, `views`, `window` paged reads (the 50-row first read and the window a closed page keeps), `locate` (finding a row past the held pages), `order` (the column a list is sorted by), `rows`, `category`, `forms`, `layout` (the chart's remembered fold and the short-window rule, L55), `words`, `synthetic`), `pages/account/` (the page: `mod.rs` state and reads, `view.rs` drawing, `shared.rs` the lists every account page shares and the kept registers, L56; `cards.rs` Account options' menu and a loan's or a property's cards, `options.rs` every option's sheet, `loan.rs` and `property.rs` the cards' contents, L90–L92) | `register::Backend` sends the page's requests to the grant or the synthetic stand-in; `register::rows::view` says what a row shows and offers; `Page::open_transaction` (and `shell::open_transaction` from another page) opens an account's register at any transaction, selected |
| Split card | `splits.rs` (UI-free: the cell's words, the card's groups, subtotals, shares and total, the card in words), `pages/split_card.rs` (drawing; `SplitCards` keeps which card is open by pointer or keyboard and where its cell was drawn) | A page with split rows wraps the split's cell in `SplitCards::trigger`, adds `SplitCards::overlay` beside it, calls `SplitCards::sync` as it draws with the focused split row, and lets Esc call `SplitCards::dismiss` first (L44, L51) |
| Row editor | `pages/editor.rs` | `CategoryPicker` (the category choice; options from `register::category::options`) and `SplitEditor` (lines that add up; emits Save, Unsplit, Cancel and writes nothing): what another page opens to edit a transaction's category or lines (#26) |
| Forms and menus kit | `kit/sheet.rs` (`Sheet`, `Return`), `kit/field.rs` (`Field`, `Choice`, `Opt`, `money_input`, `segmented`), `kit/date_field.rs` (`DateField`, `parse`), `kit/dialog.rs` (`Confirm`, `buttons`, `ButtonOrder`), `kit/menu.rs` (`Menu`, `Item`, `At`), `kit/filters.rs` (`AccountsFilter`, `AccountFilter`, `DateRange`) | Every form, date, confirmation, menu and list filter: each module's doc comment shows one short example (issue #81, L77–L79, L99) |
| Bills & income | `bills/` (UI-free: `api` reads, `cadence`, `rows`, `form`, `glow`, `synthetic`), `pages/bills/` (the page, `occurrences`, the rows' ⋯ `menu`, the form's `sheet`, `widgets`) | `bills::Backend` sends a page's requests to the grant or to the synthetic stand-in (one code path); `pages::bills::agent_anchor`/`agent_ask` are the page's one seam to the agent panel |
| Agent seam | `shell/agent_panel.rs` | `agent_panel::ask(kind, anchors, …)` opens the Ask popover on the anchors (server kinds: transaction, account, page…), enters pick mode with none, or shows the connect steps before any agent was heard from; pages call `take_pick` when an item is opened, return the selected rows from `Page::anchors`, select a reference chip's row in `Page::reveal`, re-read named rows and glow them through `live::glow` in `Page::entities_changed`, and show `AgentStore::pins` |
| Agent integration | `agent/` (UI-free: `api`, `words`, `markdown`, `time`, `fake`), `agent/store.rs`, `shell/agent_bar.rs`, `shell/ask.rs`, `shell/agent_panel.rs`, `shell/agent_cards.rs`, `shell/agent_view.rs` | The `AgentStore` entity holds the summary, settings, threads, open thread, followed change requests and pins, all watched through `reads`; views read it. `agent::fake` is an in-memory server with a scripted agent (synthetic data, tests; `PURSER_SYNTHETIC_AGENT=1` connects it) |
| Reads | `reads.rs` | `reads::watch(path, on_body, cx)`: a REST GET's body now and on change; a failure keeps the server's status and refusal (`NetError`); `reads::refresh(path)` after the person's own write. Its source is the live client when signed in (`agent::store` installs `reads::LiveReads`), else polling (30 s); `reads::set_source` swaps it |
| Live updates | `live/` (`protocol`, `registry`, `driver`, `glow` are UI-free; `mod.rs` is the GPUI `LiveHub`) | `live::subscribe(cx, name, path, query)` returns a guard (drop it to unsubscribe); `cx.subscribe(&live::hub(cx), …)` hears `LiveEvent::Answer` (the REST status and body) and `LiveEvent::Changed` (row notices); `live::glow` merges a register update and keeps a view's glows |
| Status line | `shell/status_line.rs` | The page's selection (`Page::selection_total`), live state (#5), the server and its certificate trust (#4, #34), the bank feeds (`AppState::feeds`, live on `/connections`), agent presence (`agent_bar::presence_words`), the page's key hints (`Page::hints`) and All keys; parts that do not fit whole are left out (L81) |
| Session | `shell/state.rs` (`AppState`), `model.rs` | The server and the signed-in user (the status line's), account groups with exact decimal subtotals, the Needs attention count, the Connect step |
| Server access | `grant.rs` (`AppState::api`), `net.rs` | `api.get_json(path)` / `get_list` (refresh and the 401 retry are inside); a read's error goes to `AppState::request_failed`, which acts on a revoked grant or a changed identity. `Grant::watch` and `Grant::unauthorized` are the `/live` socket's (§3 item 5) |
| Connect screen | `shell/connect_screen.rs`, `connect.rs`, `auth.rs`, `tls.rs`, `pairing.rs`, `secrets.rs`, `instance.rs`, `version.rs` | §3 |
| Needs attention | `attention/` (`wire`, `words`, `model` with `model::preview` for the Overview's card, `synthetic` are UI-free), `pages/attention.rs` (`AttentionPage::preview` is the Overview's card) | The model holds the reads, what is open and decided, and returns the cards to draw and the effects of each action (a read, a write, going to a page); the page runs them. `Grant::send_json` is the write path (POST, PATCH; the status and body come back whatever the status). `commands::ItemAction(n)` is the number keys |
| Events | `report.rs` | `report::event(cx, …)`: the JSON-lines log the desktop suite reads (`PURSER_REPORT`) |
| Kit | `kit/` (`controls`, `tab_row`, `values`, `table`, `sort_head`, `layout`; each module's doc comment shows one example), `examples/kit_gallery.rs` (every piece in the desktop's theme, for captures; not shipped) | The four buttons, the link, tabs, the segmented control, toggle chips and state pills (§17.4 Controls); one function per kind of value, in the web's words (§17.4 Values; the older `words` modules call it); the table (header, measured columns, groups, rows that open in place, the focused row, the row's end, the empty state, sorting); the reading width and the page's one scroll region |
| Charts | `charts/` (`mod.rs` shows how to put one on a page) | `ChartView::new(Request::…, state, cx)`: the read, drawing, keys, pointer, summary, hover card and anchor; the page subscribes to `ChartEvent::Opened` and asks the chart for `anchor`. A loan's payoff and a property's equity are `charts::payoff::PayoffPlot` and `charts::equity::EquityPlot`, set with the read (`set`); the payoff chart emits `PayoffEvent::OpenMonth` |

The app takes a `purser://connect` link (or an address) as its one argument. Development hooks
(environment variables) are in `config.rs`: `PURSER_START`, `PURSER_SYNTHETIC`,
`PURSER_SYNTHETIC_ROWS`, `PURSER_SYNTHETIC_AGENT`, `PURSER_BENCH`, `PURSER_REPORT`.

GPUI facts that bite: a tracked focus handle is in the Tab order only when it is created with
`cx.focus_handle().tab_stop(true)` (the element's `.tab_stop(true)` does not reach it);
Shift+Tab's order is not always the exact reverse of Tab's; a page that navigates while it is
being updated must defer (`shell::navigate` does). Assistive technology fixes an object's
interfaces when it first sees it, so a button first drawn disabled never offers its click action
once enabled: give the enabled button another element id (the Bills form's Save does).
An accessibility click on an element with no listener of its own is a synthetic mouse press at
the centre of its last bounds, which misses a control scrolled out of its list's view: a screen
reader's or voice control's press on it does nothing, or presses whatever is drawn at that point
instead (a footer's button, the status line). A short window clips a page's fixed parts too (a
sheet's footer, a dialog). Wire every control with `ui::on_press`, or the method
`.on_press(ui::pressed(cx, |this, window, cx| …))` (its click and its accessibility click run one
handler; the handler itself ignores a press on a switched-off control, since the accessibility
click arrives whatever its state). Needs attention, the Overview, the charts' range buttons
(#28), the sidebar, the Accounts list, Bills & income (page, form and End's dialog), the agent
panel, its Request done cards, working strip and popovers, the Ask popover and the Connect screen
do (#38). `gpui-component`'s Select opens its menu only from its
own click, so a Select scrolled out of view (Bills & income's Show status, the form's choices)
still takes no accessibility press; Tab reaches it from the keyboard.
`gpui-component`'s Select popup rows carry no accessible name: name each option
(`kit::field::Opt` renders a label with its words). The in-process tests'
`simulate_keystrokes` sends key presses only, and a focused button activates on release: send
both to press one (`app/tests/bills.rs`, `press`).

## 17. Design language: how a feature becomes a Linux screen

Owner (2026-12-24): "you can deviate from the web UI, to make a desktop native experience,
especially to match the design language ... of the given operating system. So in this case, how
Linux users expect their apps to look and feel." And: "The key is not just to do this, but also to
document the design language that we're trying to establish, for the Linux application, so that
way, in the future as we continue to build purser, that the translation of those features to the
experience in Linux matches what we expect."

This section is the standard every new or changed screen is built to (L70). It grows by pull
request: a screen that needs a pattern this section does not have adds the pattern here, in the
same pull request. Pages built before it are brought up to it under issue #81; where a rule here
differs from an earlier decision, that decision holds until the pull request that builds the rule
amends it in §14.

### 17.1 What the web fixes and what Linux decides

| Fixed by the shared design (the server's "Clients" section) | Decided here |
|---|---|
| What a page lets a person do, and with what permissions and safeguards | Layout, density and what shares a screen |
| Every figure and where it comes from: the server's reads, never arithmetic in the app | The controls that show and change it |
| The words: names of pages, commands, states, messages | How a form opens, how a result is reported |
| The order of a flow where the order protects the person (preview before commit, confirm before delete) | Keys, pointer behaviour, menus, selection, windows |

The test for any screen (L68): a person can do everything the web lets them do, in no more steps,
sees no less, and never sees a value as the server spells it. A difference from the web is welcome
when it meets that test and reads as a desktop app.

### 17.2 Where "native" comes from

- The desktop's own guidelines: GNOME's and KDE's Human Interface Guidelines. Where the two agree,
  that is the rule. Where they differ, the app follows the desktop it runs on (§17.5); the list of
  such differences stays short and is written down.
- Tiling desktops (Hyprland, Sway and Omarchy's setup) have no guideline of their own; there the
  keyboard rules of §6 lead and the GNOME side of a difference applies.
- Colours, fonts, light or dark, accent, reduced motion and window frame come from the desktop
  (§7, §8). The app has one shape across desktops and the desktop's own skin.
- The components come from the pinned `gpui-component` set (table, segmented control, menu, sheet,
  select, tree, notification, time). A hand-built control needs a reason the component cannot
  meet: the tab row is the kit's own look on `gpui-base`'s tabs, the unstyled layer under the
  component's, because the component's bar fixes its gaps, corners and chosen fill (L115).

### 17.3 Translating a web pattern

| On the web | In this app |
|---|---|
| A form that opens under a row, in a dialog or on its own page | The side sheet beside the page it changes (L47): labelled fields, a fixed footer, the page still visible and live |
| A "⋯" or "Account options" dropdown | A menu anchored to its button, and the same menu on right-click, the Menu key and Shift+F10 |
| A date input | The date field: shows the date in words, takes typing (`t` today, `+` and `-` a day), opens a calendar |
| A column header that is a button (`aria-sort`) | The kit's sort header (`kit::sort_head`), in `kit::table` and in the lists of transactions: the title with an arrow while sorted, spoken "Sort by Payee, sorted ascending" |
| A `<select>` | A segmented control for two to five short choices that fit (Spending's periods); a select for more; a searchable list for categories, accounts and holdings |
| A text input that completes from what the ledger has (`PayeeInput`) | A text field with a list under it (`kit::payee_field`): asked for 150 ms after typing pauses, eight at most; Down and Up move, Enter, Tab or a click takes one, Esc closes the list and keeps the text; nothing is picked until the person moves to it, so any text can be typed. The field keeps the focus and is a combo box to assistive technology; the item moved to is announced (L125) |
| Select mode: a button, checkboxes, a line above the table with the count and total | No mode: rows are selected as in any desktop list (Shift-click, Ctrl-click, Shift+J/K, Ctrl+A), and the count with its total is where the app says how many are selected: the selection bar, or the status line on a register (`pages::selection_total`, L126) |
| Tabs, pills, toggle links | Tabs for views of one list or parts of one page (`kit::controls::tabs`: cells on a line, "2 more ▾" for those that do not fit, a control of the row's own at its end; L115); a segmented control for one of a few; a toggle chip for on or off |
| A mark a person puts on a thing with one click (an account's favorite star) | A quiet icon button right after the thing's name, as tall as its line: outlined when off, filled in the accent over the chosen fill when on, its tooltip and name the action ("Remove from favorites"), with a key. In a list the mark is drawn small before the name, is not a control, and is heard before the name (L122, L123) |
| A row of small buttons of which one is on (a chart's range, its series) | A segmented control, never a row of bordered buttons; a second set of choices beside it is its own control (L111) |
| A hover tooltip or card | The same card on hover and on keyboard focus; never the only way to reach a fact. Inside a list row it shows on the focus of the thing itself (an icon is its own tab stop), not while its row is selected (L71) |
| A link with a filter in its address | Navigation that carries the filter and the row, with Back to return (§17.4, Getting around) |
| The browser's Back and Forward | The app's own history: header buttons, Alt+Left and Alt+Right, the mouse's side buttons |
| A paged table | One continuous list, read a page at a time |
| "Saved" beside a control, a toast | A notice where the person is looking; the status line only for what runs in the background |
| `confirm()` or a confirm dialog | A dialog that names what will happen and starts on Cancel (L35) |
| A filter popover of Include and Exclude checkboxes (accounts, account types) | One list with a checkbox each, grouped as the sidebar groups it, under All except / Only these; the kinds behind "Whole types…"; what is applied as chips beside the button that remove it (`kit::filters`, L99) |
| A date range: two date inputs, a select of presets | A button with the range in words ("Any date") whose panel has the presets and two date fields (`kit::filters::DateRange`, L99) |
| An amount that is a button and edits in its cell | The same in the table: Enter or a click opens the field in the cell, Enter saves and moves down, Esc cancels; the row's other edits are in its ⋯ menu (L100) |
| A button switched off with its reason (`disabledReason`) | The item stays in its menu, switched off, the reason said under it and as its description (`kit::menu::Item::disabled`, L100) |
| A file input, drag and drop, a download | The desktop's file chooser through the portal, a drop on the window (the page that takes the file takes it anywhere on itself, L107), the desktop's save dialog |
| A secret shown once (a new token, a one-time code) | On the page where it was made, with Copy and Done; never in a notice that closes by itself, never on the clipboard without the person's Copy (L105) |
| An entry's details under its row (`<details>` in a long log) | The side sheet with the entry's facts and its links, Close at its foot and no Save; the row stays focused (L106) |
| A settings page of a few settings with Save | The settings in place at the reading width, with Save and "Saved." where the person is looking; a form that adds or changes one item of a list is the sheet (L106) |
| A QR code | Drawn in the app from the text, black on white in every theme, named for assistive technology, with the text and Copy beside it (L105) |
| A Copy button | The same button, and Ctrl+C on the focused or selected rows |
| A `<details>` disclosure | A disclosure that opens in place and remembers its state where the web does; a form inside it opens in the side sheet (L86) |
| An "Explainer" (a label that explains itself) inside a table row | The same words as a tooltip, and under it while the label holds the keyboard focus: the label is its own tab stop (L71, L86) |
| A drawer with a row's details (a lot's) | The side sheet over the page, read-only, with Close and the row's actions: Enter on the row opens it, Esc closes it and the focus returns to the row (L93) |
| Tabs that are parts of one thing (a holding's lots, vesting, gains) | One page read top to bottom, its parts in order as sections; a part the web reaches from a link of its own (a holding's events and positions) opens as a section from the page's ⋯ (L93) |
| Removable chips with "+ Add" (benchmarks to compare with) | A chip per item with a quiet × named "Stop comparing with …"; "+ Add…" is a button that opens a menu (`kit::menu`) of what is not shown yet (L98) |
| A dialog whose answer recalculates as the person types (an estimate) | The side sheet without Save: the answer reads again when typing pauses (300 ms), announced as a status; the footer has Close and the answer's own next step (L97) |
| A waterfall of amounts ("where the change came from") | A table, one row per step with its bar and amount; the step that ends it is the total row (L98) |
| Fields that redraw a chart as you type (a loan's what-if) | The fields beside the chart they change (under it in a narrow window), read once typing pauses (250 ms, as the web); the chart, its figures and its table show the answer until Clear; nothing is saved (L91) |
| A switch that saves the moment it changes (a check box with `onChange` saving) | A check box in the option's sheet, saved with the sheet's Save; a switch with consequences asks first in the web's words (L72, L90) |
| A panel that opens under the page header from a menu (Account options' editors) | The option's side sheet, the page beside it live; a one-step option (Hide) acts from the menu at once (L90) |
| Settings with a side navigation | A section list that stays, each section with its state, and the section beside it; a section's tabs under its header, each its own route (`pages::settings`, L102). In a narrow page the two take turns: the list, then the section alone with its parent as the breadcrumb |
| The footer's licence and source links | The About dialog |
| The sidebar's foot: the signed-in e-mail address as a link, the appearance switch, Log out | One quiet row that names the person and opens a menu above itself: Your account, About Purser, then Sign out after a line. No appearance switch: the app follows the desktop (§7) (L131) |
| A banner above every page (an inert copy) | A warning notice above every page, under the agent bar (L81) |
| A settings card with its own fields and Save | A settings line: name, help, the value in words and Change…, which opens the side sheet; Enter or `e` on the focused line opens it; "Saved." under the line (`pages::settings::lines`, L104) |
| A card's rarely used maintenance actions behind a disclosure | The row's "⋯" menu of the thing they maintain (a connection's Fetch older history…, Re-fetch a date range…, L103) |
| A choice the browser remembers (`localStorage`: a folded group, a dismissed card) | The same choice in a file of the app's config directory (`$XDG_CONFIG_HOME/purser-desktop/`), per computer |
| Stacking at phone width | The narrow-window rules: compact rows, the agent panel over the page (L55), wrapped toolbars; nothing is cut off |
| An item card with a few actions and a "More" menu (a late bill) | One compact row: the name, a link to the item, and its facts on one line; its actions at the row's end as buttons of one kind, each with its number key (L33), wrapping under the facts where the window is narrow (L108) |
| A toolbar that wraps at a narrow width (the agent bar) | One row: shorter labels where the whole ones do not fit, measured in the UI font, then the least needed words go; the accessible name and tooltip keep the whole command (L110) |
| A chip that names an item (an agent's reference, an "About" chip) | A button that opens the item where it lives (its row, holding or page), its values written as §17.4 says (L109) |
| A form in titled groups, its choices each on one line with a result under them (how a schedule matches) | The same in the side sheet: a heading and a sub-line per group with a line between groups; a criterion is its name at the left, its choice beside it, and what it comes to in muted words with the figures in the main colour. What it would find is a table under them that follows the form (L133) |
| A list of short texts, each with a remove button, and Add | One field a line with a quiet × named "Remove bank text 1", its check box beside it, and Add under them, which puts the focus in the new field; removing one moves the focus to the next. At the most a list holds, Add is switched off with the reason as its tooltip (L133) |
| A hover card that previews what a button does (Confirm match) | What it says, on the card beside the button, so it is read without hovering; what the card already shows is not repeated (L108, L119) |
| A changed line in a list of amounts (the old amount struck through beside the new) | The same: the line on a tint of the warning colour (`pages::split_card`), its words moved to 4.5:1 on that tint, a short tag for what changed, never a sentence (L119) |
| A confirmation with an optional field (Void…) | The side sheet with the question and the field, its button in the destructive colour and always enabled (L120) |
| Text typed in a popover the browser keeps until it is sent (Ask) | Kept until it is sent or the person asks from another page; closing and opening the popover brings it back (L109) |

### 17.4 The rules

**Controls.** A control looks like a control.

- Four buttons: the page's main action (one per page, filled); a standard button (bordered); a
  quiet button for toolbars and rows (no border, a hover and focus fill); a destructive button
  (the negative colour, always with a confirmation). A link is underlined in the accent and goes
  somewhere; a button does something.
- A choice that is on looks on: the chosen tab a faint fill in the accent over the accent's line,
  a segmented control a raised segment, a toggle chip a fill. The accessible state and the drawn
  state are set together.
- A row of choices can be counted at a glance, in any font. Tabs are cells on a line that runs
  across the page, a segmented control's segments stand on their tray, and in both a hairline
  stands between two neighbours neither of which is chosen (L115, L116).
- Tabs that do not fit are never cut (L115): the row shows whole tabs, always with the chosen one
  or the one the keyboard is on, and "2 more ▾" at its end says how many are not shown and lists
  them. The arrow keys and a screen reader still reach every tab. The Overview's Needs attention card
  keeps its own strip of types, which wraps: each has its dot and its count.
- Where words and buttons share a cell, the words give way: a button, a state pill and a figure
  are never cut (`kit::table::Column::whole`, L111). A table too wide for its page puts its last
  columns under its first.
- A command that opens a form or a dialog ends in "…".
- A button whose label is a symbol ("×", "⋯", "?") is quiet and has an accessible name in words
  ("More actions for Rent"); a button with words is standard unless it is the page's main action.
- Every control is a real control with a role and a name a screen reader hears (§10); a button is
  not announced as a toggle.
- In `gpui-component` a button's drawn choice is `selected` and its announced one `toggled`: a
  choice sets both to the same value; a push button and a link set neither (a link that opens a
  page has the link role); a button that opens a menu or panel is drawn chosen while it is open
  and announced expanded (L73).

**Values.** No page prints a server field. One module writes every value.

| Kind | Written as |
|---|---|
| Date | "Dec 24, 2026"; the year is dropped in a list where every row is in the current year |
| Month, period | "December 2026"; "December 1 to 24, 2026" |
| Time | "Today 9:42 PM", "Dec 19, 6:30 AM", with "3 minutes ago" where recency is the point |
| Money | The account's currency, grouped, two decimals, negative in the negative colour |
| Shares and units | As many decimals as the value has, up to six; never trailing zeros |
| Percent | Two decimals for a return, none for a share of a whole |
| A choice the server names in code | Its words, sentence case: "First in, first out", "When certain", "Active" |
| A category or account | Its name, with its parents where the name alone is unclear ("Dining › Coffee"); a ledger path only where the person edits the path |
| A change | A sentence: "$46.30 more than November" |
| An error | What went wrong and what to do: the server's sentence for a refusal it explains, else the web's words for that case (L130); the raw answer behind "Show details" |
| A figure the server could not work out | "—", with why on hover and keyboard focus ("no cost basis") (L94) |

**Forms.** One pattern.

- Every form is in the side sheet. It names what it changes ("Add transaction · Checking"), a thing
  from a list by the name its row shows, never by another name the server stores (L128).
  Fields have labels above them; a placeholder is an example, never the label.
- Ctrl+Enter saves, Esc cancels, Enter in a single-line field moves to the next field (the
  form lists its text fields in `Sheet::next_on_enter`; a choice keeps its own Enter). Focus
  starts in the first field without a default (Add transaction's date is today's, so its payee,
  as the web's) and returns to the row or button the form came from (`kit::sheet::Return`).
- A payee is typed in the payee field (`kit::payee_field`), which lists the ledger's payees
  under it; any other name can be typed (L125).
- A choice is never typed text. A date is always the date field (`kit::date_field`): it shows
  "Dec 24, 2026", reads `2026-12-24`, `12/24`, `12/24/26`, `Dec 24` and `24 Dec 2026` (a date
  without a year takes the field's year), `t` is today and `+` / `-` step a day while it holds a
  whole date, and its calendar button opens a month to pick from; the typed text is read on
  Enter or when the field is left, so a half-typed date never filters a list. A default the
  server proposes is filled in.
- Saving keeps the page in view and shows the result in the row that changed (the live glow, §4).
  A failed save keeps the sheet open with the message beside the field it concerns.
- Anything that deletes, voids, closes or cannot be undone asks first, names what it will do in
  the web's words, and starts on Cancel. Its button carries the action's name, never "Confirm".
- A question raised inside a form or an editor (Remove the split, a setting with consequences)
  asks in place, under what raised it, with the focus on the choice that changes nothing; Esc
  takes that choice (L72).

**Tables and lists.** A list of like things is a table.

- One header row; columns aligned; amounts and counts right-aligned in tabular figures; a column
  of dates or amounts is measured in the UI font so it never wraps (L52); a column of words ends
  in an ellipsis and has a maximum width, so two columns a person reads together stay together.
- The focused row is highlighted; j and k and the arrows move; Enter opens the row or its menu;
  the row's actions are one "⋯" at its end (L47, L59).
- A header sorts where sorting means something (`kit::sort_head`): a press sorts, a second one
  reverses, the arrow is on the sorted header alone (↑ ascending, ↓ descending) and its spoken
  name says the direction; it is a tab stop that Enter and Space press. Holdings remembers its
  sort, column set and period between visits; a list of transactions keeps its order with its
  view only (L132).
- Groups have a heading row with a subtotal; children are indented under their parent and open
  in place (→ opens, or steps into an open row; ← closes, or goes to the parent; a click on the
  row or its ▸ opens or closes it; Enter still opens the row or its link). Several can be open.
- A value the person changes often (a budget's amount) is edited in its cell: Enter opens the
  field, Enter saves and moves to the next row, Esc cancels; everything else about the row is in
  its menu or a sheet (L100).
- A label over each value, block after block, is never used for a list. A single thing's facts
  are a line of facts or a few figures in tiles.
- An empty list says why it is empty and what to do; "No transactions match" is only for a filter.

**Menus and selection.**

- A menu opens where it fits and stays inside the window: under its row or button, above it
  where there is no room below (and above a control at the foot of a column, as the sidebar's
  account row), at the pointer for a right-click; a menu taller than the window scrolls
  (`kit::menu`). A second press on a menu's own button closes it. Esc closes it and returns focus to its row. Each item shows its key.
  A row's information stays on the row and its actions go in the menu (History included). An
  action that cannot run here stays in the menu, switched off, with the reason under it.
- Right-click, the Menu key and Shift+F10 open the menu of the row, sidebar account or card under
  them: the same items as its "⋯".
- Shift-click selects a range, Ctrl-click adds or removes one row, `Shift+j` and `Shift+k` extend
  from the keyboard (§6). Ctrl+C copies the selected rows as text, one row a line, its cells
  separated by tabs in the order the list shows them; the row's menu offers the same as Copy.
- A selection says how many rows it has and what they add up to, as the server adds them, in one
  line of the same words everywhere (`pages::selection_total`): `12 selected · -$418.20 · 2 not
  added`. The count shows at once; the figure is asked for 150 ms after the selection settles
  and again when the list changes, and the one before it is dimmed meanwhile. Ctrl+A, or Select
  All beside the count, takes every row the filters match; actions on rows take rows chosen one
  by one (L126).

**Getting around.**

- Every page header has the same parts in the same order: Back and Forward, where you are (a
  breadcrumb where there is a parent), the page's facts, its menu, its one main action. Back and
  Forward stay beside the title; the title with its facts takes one line where it can, and the
  menu and the main action wrap under it rather than squeeze it (`kit::page_header`, L86).
- Going back restores the page as it was left: filters, scroll position, selected row. One step
  back is the page itself; further back the page opens again and restores the view it saved
  (`Page::save_view`). Back and Forward are in the page header on every desktop, never moved
  into GNOME's header bar (L80).
- A link to a transaction opens its account with that row selected and in view; a link to a
  filtered list opens the list with that filter.
- Every action has a key and a pointer path (L4) and a command in the registry (§16), so the
  palette, the `?` list and the status line hints include it.
- Standard desktop keys work beside the single-letter keys of §6:

| Key | Action |
|---|---|
| `Alt+Left` / `Alt+Right` | Back / Forward |
| `Ctrl+F` | Search, as `/` |
| `Ctrl+N` | The page's new item, as `n` |
| `Ctrl+,` | Settings |
| `F2` | Rename the focused account, budget, category or device |
| `Menu`, `Shift+F10` | The focused item's menu |
| `Ctrl+C` | Copy the selected rows |
| `F1` | All keys, as `?` |
| `[` / `]` | On a report with a period (Spending): the period before or after, of the same length |
| `Ctrl+Q` | Quit |

**Feedback.**

- After an action the app says the result where the person is looking, in the words the web uses
  for that result. "Request accepted" is never the message.
- Loading keeps what was on screen, dimmed, until the new answer arrives; a first load shows the
  page's shape, not a blank page.
- The status line shows only what is true and fits its width: a register's selection, the live state, the server, the
  bank feeds, the agent, and the keys for the focused view. Each part is a button to its page.
- Nothing fails silently: a command that cannot run here says why, in a notice over the page
  that names where it works and closes by itself after a few seconds or with Close (L81).
- A failure is one sentence (`kit::notice::error_sentence`): the server's own where it explains a
  refusal in words, else the app's, in the web's words where the web has them (L130). The raw
  answer is behind "Show details".
- A refusal the person can fix says how, in place of "Could not load …" or "Ask an
  administrator", and offers the action beside the words. The one there is: this device signed in
  before it could use the account's permissions, with **Sign in again…** (`kit::notice`:
  `Notice::failed` for a read, `error_sentence` for a write; a notice or a sheet's error line
  that shows those words brings the button). The server's own text is left out where it would send
  the person somewhere that cannot fix it. A refusal is told from its code, read in one place
  (`kit::notice::server_detail`), never from its text (L113).
- A section that shows a setting it could not read says so; a dash or a missing line is not an
  answer (L113).

**Charts.** §9 holds the chart kit. Every chart has a value axis with two or three labels, a
legend that names each line or mark, and the same day card on hover and on the arrow keys.

- The value axis labels the plot's own high and low in short form ("$18.7k", "2.5%") and at
  most one round value between them, on faint lines at the left; no tick marks or axis line.
- The legend is a row of keys under the plot, each a swatch drawn as the mark is (a line,
  dashed for a forecast or the money added, a box for a band or a bar's part, a tick), only for
  what the plot draws. A key that needs explaining is a tab stop with its tooltip (L57).
- A chart is a list of days or bars: the arrows, j and k, Page Up and Page Down a week, Home and
  End. Stepping buttons under a chart ("Previous date", "Next date") are never used.
- A chart that shares a page with a list (the account page) is the short chart: 170 px of plot,
  its figures in a column beside the plot where the page is wide enough and on one line above it
  otherwise, so it can show by default (L86).
- A chart with nothing to draw says why in the web's sentence for it ("No balance history yet.")
  where the plot would be, never an empty plot or a row of empty bars.
- A mark that also belongs in a table (a budget bar) is built once as a piece both draw.

**Layout.**

- Tables use the width of the window. Forms, settings and reading text stop at about 48 rem.
- One scroll region per page where a list is the page (L55); what frames the list stays fixed.
- What a person opens a page for is visible without a click at the app's smallest supported
  window. A chart may fold; it is not hidden by default on an ordinary screen.
- Every screen is checked in a proportional and a monospace UI font, light and dark, at the wide
  and the narrow window of the desktop suite (§11).

**Words.** The server's "Clients" section owns the words; this app adds none of its own for a
thing the web already names. Sentence case. A manual transaction is "manual transaction".

### 17.5 What differs by desktop

| | GNOME | KDE Plasma | Tiling desktops |
|---|---|---|---|
| Window frame (§8) | The app's header bar | The desktop's title bar | None |
| Colours, accent, font (§7) | Settings portal | Settings portal, `kdeglobals` font | Omarchy's theme where present, else the portal |
| Button order in a sheet or dialog (`kit::dialog::buttons`; KDE is `XDG_CURRENT_DESKTOP` listing `KDE`) | Cancel, then the action at the trailing edge | The action, then Cancel | As GNOME |
| File chooser and save dialog | The portal's | The portal's | The portal's |
| Where the sign-in is kept (§2) | GNOME Keyring | KWallet | The Secret Service that is running |

Nothing else differs by desktop. A new difference is added to this table with its reason.

### 17.6 Before a pull request adds or changes a screen

1. List what the web's page lets a person do and see: every control, state, message and empty
   or failed case. The server issue's shared design is the source.
2. Turn each web pattern into its Linux pattern with §17.3. A pattern that is not in the table is
   added to it in this pull request.
3. Check the screen against §17.4: no server field printed, every form in the sheet, every list a
   table, every action with a key, a pointer path and a command.
4. Capture the screen and the web's page on the same synthetic data, side by side, in a
   proportional and a monospace font, light and dark, wide and narrow. The pull request shows
   the captures.
5. Record what a person would notice that this app does differently from the web in §14, with
   the owner's words or, where the owner left the choice to the builder, as the builder's choice.
