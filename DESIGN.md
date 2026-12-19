# Purser for Linux — Design

Ground truth for this client. The behaviour every Purser app shares (pages, words, flows, the API)
is defined once in the Purser server's DESIGN.md "Clients" section
(server issue #1329). This document records what is **specific to Linux**
and how this app builds it. If the two disagree, the server's DESIGN.md wins on shared behaviour;
raise the conflict instead of diverging.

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
  it closes; the agent panel subscribes to its thread reads (#8). The session subscribes to the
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

## 5. Beta scope

**In:** Overview, Needs attention, Bills & income, the Accounts list, the account page (summary band,
balance and forecast chart, register with All activity / Not cleared / Upcoming, search, filters,
Add transaction, row menu and row history), Search every account (its own page, L50), and the whole agent integration (agent group, Ask, Have
it change, Ask about this page, agent panel, queue, connect steps, Request done).

**Out of the beta, expected soon after** (owner: "The beta will move quickly to a full version so
missing is okay"): Transactions, Spending, Budgets, Investments, Import, Settings, the Account
options menu, and the loan, equity and holdings cards.

**No links out to the web app** for anything missing (owner, 2026-12-13: "let's introduce new
features but not link to web for missing"). A page is in the app, or it is not shown.

### The account page and register (issue #7)

The web page (`pages/AccountRegister.tsx` and `components/register/`: `AccountHeader`,
`BalanceSummary`, `RegisterTable`, `RegisterRow`, `AddTransaction`, `RowHistory`, `VoidForm`,
`SearchHelp`, `lib/registerViews.ts`) control for control. The UI-free part is `register/`
(the reads, views, the paged window, what a row shows and offers, the forms, the words, a
synthetic stand-in); the page is `pages/account/`; the row editor other pages reuse is
`pages/editor.rs` (L47).

The page has one scroll region, the register (issue #50, L55): the header, the summary band, the
chart, the tabs, the filters and the column heads stay at the top, Not cleared's total and the
footer at the bottom, and the register fills the window between them. The chart folds (Show
chart / Hide chart, `g`), and a window too short for it and eight register rows starts with it
folded. The web keeps its single document scroll; the data and controls are the same.

| Web control | Linux |
|---|---|
| Breadcrumb Accounts › name, the name with hidden and closed badges | The same; Accounts opens the app's Accounts list |
| The type's icon, naming the type on hover and focus; labelled fields saying only what is set: Synced through and Last synced, or Transactions: Entered by hand; Holdings from (brokerage); Minimum balance; Statement closes (purser#1489) | The same icon (the Accounts list's), fields and words (`register::words::type_name`, `fields`); the icon is a tab stop whose name shows while focused (L58). Account options › Account type… stays in the web (L10) |
| Sync now (the account's connection) and its result line | Button, the palette's "Sync now"; the same result words (`accounts::sync_line`) |
| Balance (an account without the summary band) | The same |
| Balance summary band: Purser balance with its card, credit remaining or over the limit, the pill (N not cleared · $X → Not cleared; Same; Difference; not compared), the online balance with its card, "as of" and the stale age, "The bank sent no balance to compare" | The same words; each card is the figure's tooltip and part of its accessible name; the not-cleared pill is a button that opens Not cleared |
| Balance and forecast card, a day opening the register on that day (Upcoming for a day ahead); its legend (Balance or Amount owed, Forecast · N scheduled or No scheduled transactions, Estimate range, N matches to confirm) and Could dip as its own warning line, each explaining itself on hover and focus; "Click to see it in the register" in the day card (purser#1490) | The chart kit (§9); the dates are set to the day, with "Showing ⟨day⟩" and "Show all days"; the card folds (L55); the legend and the Could dip line as on the web, their hints shown while focused (L57) |
| Views: All activity, Not cleared (its count), Upcoming, with their hints | Tabs with the same words and hints |
| Search with "?" syntax help; "Did you mean …?" | The search field (`/`), the "?" button listing the web's examples; the suggestion is a button |
| Status: All, Pending, Posted (All activity) | Toggle buttons |
| Start and end dates | Fields typed as YYYY-MM-DD (L35's precedent) |
| Needs review with its count; Show voided | Toggle buttons with the same words and help |
| Add transaction: date, payee, memo (purser#1487), category or account, direction, amount, its help line, Save, Cancel, "Saved. …" | The same form above the register (`n`; Ctrl+Enter saves, Esc cancels); the same words |
| Columns: cleared mark, date, payee (a transfer by its other account; a scheduled row's calendar icon before it, purser#1485; the second line: the person's memo, purser#1487), category (picker), amount, balance, History, More actions | The same columns; the calendar icon's explainer shows on hover and under it while the row holds the keyboard focus, a click on it or the menu's "Open schedule" opens the schedule (L61); the mark's words are its tooltip and spoken; the category cell is a button that opens the picker (also "Change category…" in the menu) |
| A split's category: its main line "+N" (or "Split from ⟨account⟩"), the split card (decision 210) on hover and focus, "Click to edit the lines" | The same button and card; the card opens on hover and while the row has the keyboard focus, and the row's spoken name carries it (L44, L51) |
| Row tags (Void/VOID, Expected, Needs review with its reason, a split entry's state); how a row got its category and who linked a transfer are in its History, not tags (purser#1484) | The same tags and words, spoken with the row; History shows the server's words (L60) |
| Recommended split, Recommended transfer and Recommended match in the Category cell, each previewing what accepting it does on hover and focus (purser#1486); decisions: Link transfer…, Not a transfer, Match, Not this one, Accept…, Send to AI for categorization | The same chips, previews and words; a preview opens on hover and while the row holds the keyboard focus, and the row's spoken name carries it; the decisions are buttons after the chips; Link transfer and Accept open the side sheet (L47); the recommended split's chip and the menu's "Recommended split…" open its card on Needs attention (L62) |
| "Changed from X · Undo" after recategorizing a posted row; the AI's answer | The same, in the category cell |
| "Marked as a securities trade. A rule for rows like this one is waiting in Needs attention." | The same words; Needs attention is a button to the app's own page |
| More actions: Ask ⟨agent⟩ about this, Have ⟨agent⟩ change this, then Edit, Find transfer, Find transfer… (a one-sided bank row with no recommended transfer, purser#1491), Post, Split…, Confirm category, Recategorize with AI, Void…, Restore, Unlink transfer, Enter, Override, Mark paid, Skip, Delete | The row's menu (Enter, or the ⋯ button) with the agent's items first, then History, Change category…, and the row's actions; Unlink, Skip and Delete ask first in a dialog that starts on Cancel |
| Panels under a row: edit, override, void (reason, the duplicated row, note), accept (note), split editor, Mark paid (no feed: Paid; else the bank row), Find transfer, Link transfer ("Link these automatically from now on") | The side sheet over the page's right side (L47): Ctrl+Enter saves, Esc closes |
| History (who made the row, how and when, its text from where it came: "Bank text", "Imported text" or "Text entered", purser#1487; the changes since) | The History button and menu item; the side sheet; the same words (L64) |
| Not cleared's note and its total | The same words |
| Paging: "Showing 1 to 50 of N transactions", Previous, Next | One list as long as the read (L46); the footer says "Showing 1–200 of 50,000 transactions" for the 200-row page the focused row is on; Previous and Next move a page |

Out of the beta on this page (L48): the Merge… panel and Not cleared's reconciliation of split
entries, a posted row's "Edit transaction…" (the reviewed correction) and "Undo edit", the
transfer partners offered when a category choice names an account past the transfer window,
the recommended split's panel (its chip opens the card on Needs attention, L62), a value change's Undo and a merge record's Unmerge,
the split editor's backing rows, Detach and "Takes any difference", Link transfer's "Also link
the earlier ones", and a linked transaction outside the held pages ("Linked transaction", "Open
transaction in its current account"). The owner approved these cuts on 2026-12-16: "go ahead
with the recommendations". The Account options menu and the type cards are out with L10.

### The Accounts list (issue #12)

The web app's Accounts page, row for row: each account with its icon, name and ledger path, its
type in words with hidden and closed badges, and its balance in its own currency; the sidebar's
groups (Banking, Credit cards, Investments, Property, Loans, Other) with their counts and exact
decimal subtotals ("Mixed currencies" when a group mixes them); under Investments, when its
accounts span more than one group, the sub-groups Brokerage, Retirement and Other with their
subtotals (server #1343, decisions 321 and 336); Show hidden and Show closed; Sync now when a
connection that is not removed exists. The page subscribes to its read on `/live`, so a balance
changes in place and glows with its old value struck through (§4). The sidebar's groups come from
the same grouping, so Investments shows the same sub-headings with their subtotals there (as the
web sidebar does). Linux-specific: L29–L31.

### Bills & income (issue #11)

The web page (`Schedules.tsx`, `schedules/ScheduleForm.tsx`, `ScheduleLines.tsx`) control for
control, as one Linux page (L35):

| Web control | Linux |
|---|---|
| Show status (Active, Paused, Ended, All) | The header's Show status choice |
| Detect now; its "Detection found …" notice | Header button and the palette's "Detect now" |
| New scheduled transaction | Header button, `n`, the palette |
| "N suggestions await a decision on the Needs attention page" | The same words; Needs attention opens the app's own page |
| One card per account, "N scheduled · next due …", View forecast → | The same; View forecast opens the account's page in the app |
| Table: payee or account, category, repeats, amount (estimate "≈", "pays balance", "from history", its basis on hover), next due, status | The same columns and words (`bills::rows`, ported from the web helpers) |
| The row's name opens the form; the row's ⋯ menu ("More actions for ⟨name⟩"): Show occurrences / Hide occurrences, Edit…, Pause / Resume, End… with "End X? This is permanent; history stays." (decision 418) | The same name and menu (L59): the ⋯ button at the row's end or Enter on the row opens it; `o` and `e` stay; an ended row's menu has only its occurrences; Pause or resume and End also from the palette; End asks in a dialog that starts on Cancel |
| Occurrences: due, slot, amount, Entered / overdue, basis badge, certainty (a disclosure of its details), "Waiting for review of the proposed match." | The same, as rows in the page's list (j/k reach them; each is an agent anchor); the certainty is a button on the row that shows or hides its details (L59) |
| Occurrence actions, an expected occurrence's ⋯ menu: Enter, Override… (amount, date), Statement… (balance as printed, closing date, minimum due) on a card payment, Reset on an override, Skip; Update evidence (dimension, certainty, source, as of, evidence, value) | The occurrence's ⋯ menu (the button or Enter on it, L59): Enter, Override…, Statement…, Reset, Update evidence… / Hide evidence, Skip; the same fields, in a form under the occurrence with the focus in it; Save, Cancel or Esc give the focus back to the occurrence |
| Recently matched occurrences (N, up to 50) | A disclosure button with the same words |
| The form: every field, in the web order (account, category or transfer to, payee, memo, split lines with "Use a transaction's lines…", repeats and its day/weekday/month/rule, ends, date certainty, starts from, enter automatically, amount kind, estimate basis, card payment, later payments, statements to average, amount, amount may differ, within amount or percent, dates within, Advanced: the bank payee rule and its preview), its help words, its summary and what blocks saving | The same, in a side sheet over the page's right side (`bills::form` holds the logic). Dates are typed as YYYY-MM-DD (no date picker in the beta); Save and Cancel stay in the sheet's footer; Ctrl+Enter saves, Esc cancels |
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
| Header: the ledger day ("Sunday, December 13, 2026") | The same, from the net worth read's ledger day |
| "Bank feed synced 2 minutes ago" / "Bank feed not synced yet", its exact time on hover, linking to Settings → Connections | The same words and hover, as plain text (L43) |
| Sync now (every connection; members too), its result line | The same button and line, shared with the Accounts list (`pages/sync_now.rs`); the palette's "Sync now" |
| Net worth card: today's figure, the change over the window, the window switch (only the windows covered), the chart, Assets and Liabilities | The chart kit's Net worth chart (its tiles, ranges, day cards and keys, L36) |
| Including unvested, Assets including unvested, Valuation incomplete, Stale prices, the Unvested stock disclosure and its details | The same lines from `GET /networth/potential`; the disclosure is a button |
| Needs attention card: the counted levels, a tab per problem or decide type and one for Recommendations, the tab's help line and first three items with every button, See all N, Review N, Done for you · N … See it / See them, Retry attention checks, a type's Retry | The same, drawn by the Needs attention page's own cards (L42); the links open the app's Needs attention page on their type |
| Spending in {month}: total, budget line (exactly one active budget), the five largest categories and Everything else, Income / Spending / Left over | The chart kit's Spending chart (its bars and tiles) titled "Spending in {month}", the budget line under its tiles |
| Spending report (link) | Not shown: the Spending page is not in the beta (L43) |
| Coming up: the soonest expected rows of the next 30 days (date, name, account, amount, ≈ for an estimate), each linking to its account's register; "Nothing expected …"; a planned row is asked about as its schedule's occurrence | The same rows; Enter or a click opens the account's page; a planned row's agent anchor carries its occurrence's date (L44) |
| Coming up's forecast line per checking account (up to two): "… falls below … on …, lowest … on …" or "… stays above … for the next 30 days.", linking to the account's forecast | The same words from each account's balance chart read (forecast alone, 30 days); an entry of the list that opens the account's page |
| Bills & income (link) | A button: the app's Bills & income |
| Recent transactions: date, payee (transfer named "Transfer to/from …" with its second line), category (split's main line +N with the split card on hover; Needs review), account, amount, Pending; the row's pin | The same columns and badges; the split card on hover and keyboard focus (L44, L51); the pin opens its agent request; Enter or a click opens the account's page |
| All transactions (link) | Not shown: the Transactions page is not in the beta (L43) |
| Live rows (glow, previous values, the agent's name) | `/live` subscriptions for every list read (§4) |
| First-run checklist and New bank accounts (administrators) | Not shown: setup stays in the web app during the beta (L43) |
| The Accounts card below the large breakpoint | Not shown: the sidebar always lists the accounts (L43) |

### Search every account (issue #37)

On the web, "Search every account" opens the Transactions page, which is not in the beta. The
app has its own Search page instead (owner, 2026-12-16, adopting issue #37's recommendation: "go
ahead with the recommendations"): a query field and one list of the matching transactions across
every account. The UI-free part is `search.rs` (the read, a row across accounts, the words); the
page is `pages/search.rs` (L50).

| Web control (`pages/Transactions.tsx`, the sidebar's search) | Linux |
|---|---|
| The sidebar's "Search every account" field | The same field; Enter opens the Search page with its results. `/` reaches it on any page without a search of its own; the palette's "Search…" opens the page with its field focused |
| "Search transactions" field, typed text searched once typing pauses (250 ms), with the "?" syntax help | The page's field, the same pause, the same "?" list (the register's) |
| "No transactions match." and "Did you mean …?" | The same words; the suggestion is a button |
| The read: `GET /transactions` without an account, All activity's statuses, `with_category_provenance`, `q`, `limit`, `offset` | The same read, a page of 200 at a time as rows come into view (L46's window); live on `/live` like the register (§4) |
| The rows: the register's table with an Account column in place of the balance; a transfer under its outgoing account, as money out (`acrossAccountsRow`) | The register's row cells (`pages/register_row.rs`, `register::rows::view`): date, payee or "Transfer to …" with its second line and tags, category with its provenance, amount, account; spoken payee, amount, date, cleared state, then "in ⟨account⟩", the category and the tags |
| The account name links to its register | Enter or a click on the row opens its account's register at that transaction, selected (L50) |
| "Showing 1 to 50 of N transactions", Previous, Next | "Showing 1–200 of N transactions" for the focused row's page, Previous and Next (as the register, L46) |
| "Every account, newest first." | The same order (the server's) |
| Account, posting-account, Category, Status, Start and End date filters; Needs review with its count; the payee filter tag | Out of the beta (L50) |
| The row's editing: category picker, decisions, More actions, History; Add transaction | Out of the beta on this page (L50): the register the result opens has them all |
| Every transaction without a query (the Transactions page) | Out of the beta with the Transactions page (L10): without a query the page asks for one |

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
| `Shift+j` / `Shift+k`, Shift-click | Add rows to the selection (up to 20, as on the web) |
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

Standard desktop keys complete the table (L17): Tab and Shift+Tab move between the regions
(sidebar, agent bar, page, agent panel, status line) and their controls; Home, End, Page Up and
Page Down move in any list; the arrow keys resize the agent panel from its focused edge. A command
without a key of its own (go to a page, Sync now, Sign out) is reached from the keyboard through the
palette. The `?` list, the palette and the status line's hints are all built from the one command
registry (§16), so they cannot disagree with the keys. On a chart, ← and → step through its days
(or bars) as well, Page Up and Page Down move a week, Home and End go to its ends (L36).

The palette's command names are the shared list from server #1334 (pages, accounts, the agent
tools, Sync now, Add transaction, New scheduled transaction); until the server's DESIGN.md
"Clients" section publishes the list, #1334 is the source and the names live in one table here.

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
- **The status line** at the bottom: live state, server, the signed-in person and certificate
  trust, bank feed sync, agent presence, and key hints for the current view. It is the one place
  the server and the person are named; the sidebar does not repeat them (L45).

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
resolved through `fc-match`, so the app never asks for a font that is not installed. Reduced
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
  shaded; minimum balance or credit limit line in the warning colour; negative values red; the same
  hover card layout; arrow keys step through days and Enter filters the register to that day; the
  pointer gives the same results.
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
  line below zero (red). The date axis ticks months as the web app does. Bars use one scale for
  every bar (the geometry is the app's, server decision 335). Colours: history and bars in the
  accent; reference lines and the even-pace tick in the warning colour; over budget and below
  zero in the negative colour; everything from the theme tokens (§7).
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
  nearest day; an 8 px ring marks each scheduled day on the line (not today's point, not the
  extreme's dot, none where a day is under 2 px wide), and a row under the date axis marks every
  scheduled day (its target is the snap, 24 px wide; the active one grows), the plot growing by
  the row's 18 px. The guide line runs from above the plot through the row and the active point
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
- **Placement.** The account page shows the Balance chart between the summary band and the
  register (issue #7); the Overview (issue #9) shows Net worth and Spending in {month} (the
  month to the server's ledger day, which the net worth read carries, the five largest
  categories, as the web card asks), and Coming up's forecast lines come from each checking
  account's Balance read with the forecast alone.

## 10. Accessibility

- GPUI's accessibility tree reaches AT-SPI; Orca is the reference screen reader.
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
- **The shell's checks (issue #3):** the command palette (shared names, choosing, Esc and Close),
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
  screenshots of both pages. Until the suite's Purser image carries the chart reads (#1333, in
  the next server release), the stub answers them with the app's synthetic reads
  (`app/src/charts/synthetic/`, the server's response schema) when Purser has no such route, so
  the suite's charts do not match the seeded register's balances; that is accepted until then.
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
  following #1331's protocol, until the suite's Purser image has it): a server-side write reaches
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
  again; a row's menu starts with Ask and Have it change; its History opens in the side sheet
  with the history's lines; Add transaction opens and cancels; where the suite can type, `j`,
  Enter (the menu), Esc and `/` with a search. The check writes nothing to the shared server.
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
  status listed, so the Bills check's ended schedule is there) and the form's Advanced on Bills &
  income, the change request's thread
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
  metainfo, the icon and the licence.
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
  a safety net, and the status line says so (§13).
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
| L39 | The connect steps say in words that a Purser admin creates the agent's token in Settings → Agents & API, with no link, and leave out the web's "Not now / Hide agent tools" (a Settings write): Settings is not in the beta. An admin way to hide the agent tools is out of the beta until Settings is in the app | L9: "let's introduce new features but not link to web for missing" (issue #8); hiding the agent tools: "out of the beta (until Settings)" (coordinator for the owner, 2026-12-14) |
| L40 | An answer's reference chips for things the beta has no page for (budgets, rules, categories, holdings) are plain labels; transactions select their row, going to its account page when needed, accounts open their page, and schedules open their form on Bills & income (as Needs attention's Edit schedule does, L35). The panel says when in relative words ("just now", "3 minutes ago", "yesterday", then the date); absolute clock times wait for a household time-zone source | L9: "let's introduce new features but not link to web for missing" (issue #8); relative times only: "fine for the beta" (coordinator for the owner, 2026-12-14) |
| L41 | Request done stays an in-window card at the bottom right of the page area until dismissed, with Show what changed, Open in panel and Ask a follow-up; no desktop notification | L11: "no notifications yet" (issue #8) |
| L42 | The Overview is parts in the web's order, each a Tab stop (Sync now, the Net worth chart, the Needs attention tabs and entries, the Spending chart, Coming up and its Bills & income, Recent transactions); inside a part j/k, the arrows, Home and End move and Enter opens; the page opens on the Net worth chart. The Needs attention card is the Needs attention page's model and cards in a preview form (`AttentionPage::preview`): the web card's first three items per tab (the issue says "first item"; the web, which parity follows, shows three) with every button, the number keys and panels of L33; its tabs are buttons; See all N, Review N and See it / See them are entries of its list that open the Needs attention page on their type (`Route::NeedsAttention { type_key }`, the web's `?type=`). Coming up's forecast lines are entries after its rows | Issue #9: "Keyboard: Tab between cards"; "Acceptance: parity with the web Overview minus web-only links"; L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse." |
| L43 | Not on the Linux Overview: Spending report and All transactions (their pages are not in the beta), the bank feed line's link to Settings → Connections (the line is plain text with its exact time on hover), the administrators' first-run checklist and New bank accounts card (setup), and the Accounts card the web shows below its large breakpoint (the desktop's sidebar always lists the accounts). Net worth's chosen window lasts while the page is open (the web keeps it in its address) | L9: "let's introduce new features but not link to web for missing"; issue #9: "bank feed sync line (plain text, no link out)", "Links only to pages in the app (L9)"; server #1329 §3: "Setup and administration (first run, tokens, connections, Plaid Link, imports, settings) stay in the web app" |
| L44 | Recent transactions' split cell names the main line and the others' count. Server decision 210's grouped split card (the lines grouped Income, Expenses, Transfers and Other, largest first, each group with its subtotal, or each line's share when every line is of one kind and runs the total's way; an account line still waiting for its bank row marked under it; the bank total, "Deposited to" or "Paid from" the split's account) opens on hover and on keyboard focus there and in the register's split cell, where it also says "Click to edit the lines" and, seen from the register of an account one of its lines books to, "One line of a split on ⟨account⟩" with that account's line marked, as on the web. The card is built once: its content in `splits` (UI-free, shared by `register::rows` and `overview::words`), its drawing and its pointer and keyboard state in `pages/split_card.rs`. A Coming up row from a schedule is asked about as its schedule's occurrence with the occurrence's date, read from its schedule (`GET /schedules/{id}`, as the web's `scheduleOccurrence` does) | Built with issue #9; the occurrence date and the card in both places with issue #39: the owner (2026-12-16, "go ahead with the recommendations") on the occurrence date ("Pass the date, the way the web's anchor does") and on the card coming with the register; the #31 merge note (2026-12-16): "building decision 210's grouped split card on hover, and from the keyboard, for a split row in the register and for a split transaction on the Overview, matching the web" |
| L45 | The sidebar names neither the server nor the person: the status line's server item does ("Server: purser.example.com, signed in as alex@example.com, pinned Purser CA", whole in its tooltip and accessible name; the web shows the email in its sidebar's foot). Its spacing follows the web's sidebar, in rems so it grows with the text: its width steps with the window's: 20rem (320px) from an 80rem (1280px) window, wider than the web's 17rem so an account's name and balance fit side by side even in Omarchy's monospace font; 18rem (288px) from 75rem (1200px); 16rem (256px) below, so a narrow window's page keeps its width. The window's width is its own, without the shadow and resize edges a floating client-side window draws around itself; 14px by 20px padding and 20px between the header, the list and the footer (the footer set off by a line); page rows 36px, accounts 32px, groups 28px, sub-groups 24px, 2px between rows, 20px before the accounts; accounts not indented under their group (as on the web), balances in the secondary colour so names lead, a negative one still in the negative colour | Issue #34 (owner's pilot feedback, 2026-12-15): "Remove it from the sidebar and keep the footer. If the signed-in user appears nowhere else, add it to the status line's server item"; "Give it room: taller rows, more space between sections … balances in the secondary text colour so names lead … Keep it keyboard-first and scaled with the desktop's font settings." The spacing and the 320px width, approved by the owner from the PR's screenshots (2026-12-16): "go ahead with the recommendations" (the recommendation: "approve, and widen to 320 px"). The steps are the coordinator's detail call (2026-12-16), made because GNOME's 1260px window at 320px left the page too narrow: the chart's range buttons wrapped and the register showed about 2½ rows. The steps keep the owner's intent (320px so long names fit wherever there is room) |
| L46 | The register reads a page (200 rows, the server's largest `limit`) at a time as rows come into view, at most two reads at once and 40 pages held; the list is as long as the read's total, and the accessible list carries each row's position and the total. It subscribes to its first page and the pages in view (at most three more, once the scroll rests), replacing L20's head page; an answer whose total moved re-reads the pages out of view as they return. The footer counts per page as the web does ("Showing 1–200 of 50,000 transactions") with Previous and Next | Issue #7 (from the spike, PR #14): "Fetch pages on demand as the person scrolls (keep the register's REST paging), never the whole account up front … expose the true row count"; L20: "Issue #7's register revisits the window"; coordinator for the owner (2026-12-14): "subscribe to the visible rows instead", "make the register page or window its reads so the 50,000-row performance gate still passes without full reloads", "label it so ('Showing 1–200 of 50,000'), as the web does" |
| L47 | A register row is one line of the virtual list (two text lines high): Enter (or the ⋯ button, or a double click) opens its menu, the agent's items first, then History, Change category… and the row's actions; `e` opens Edit where the row has it. The forms the web opens in a full-width row under the row (edit, override, void, accept, split, Mark paid, Find transfer, Link transfer, History) open in a side sheet over the page's right side (Ctrl+Enter saves, Esc closes), as Bills & income's form does (L35), so the register keeps its width. The register is the page's one scroll region, between fixed parts above and below it (amended by L55 for issue #50; it replaces "the page scrolls above the register, whose section is about a window high and comes into view when the register is used"); a list narrower than 820 px leaves out the balance column and the row's History button (the balance is in the row's spoken name, History in its menu). Assistive technology's activate (AT-SPI's one action) on a row opens it as Enter does. The category picker and the split editor are one reusable row editor (`pages/editor.rs`) that Needs attention's edit-then-accept forms (issue #26) open; their recurrence input is the Bills & income form | Implements L4 ("Being keyboard friendly is a first design choice for linux. But we also support mouse.") and L35's side sheet on the 50,000-row virtual list, whose rows have one height (the §11 frame-timing gate); coordinator for the owner (2026-12-14): "keep it a component another page can open" (#26). The one scroll region: the owner's pilot feedback (2026-12-16), "the scrolling is also very strange, the individual panes for the registry and the rest of the account page, make it behave strange", and his "agree" to issue #50's layout (L55) |
| L48 | Out of the beta on the account page, expected with the full version: the Merge… panel and Not cleared's reconciliation of split entries, a posted row's reviewed "Edit transaction…" and "Undo edit", the transfer partners offered for a category past the transfer window (the choice records the transfer as the web does when there are none), the "Split like last time?" card's panel (the tag shows), a value change's Undo and a merge record's Unmerge, the split editor's backing rows, Detach and "Takes any difference", Link transfer's "Also link the earlier ones", and a linked transaction outside the held pages | Approved by the owner, 2026-12-16 (PR #31's list): "go ahead with the recommendations"; "The beta will move quickly to a full version so missing is okay" (L10); L9: "let's introduce new features but not link to web for missing" |
| L49 | The balance projection's scheduled days (§9) on Linux: `[` and `]` are chart keys (context `Chart`, so never while typing), listed in §6 and the `?` list; Esc lets go of a pinned card before it closes anything else; a pinned card shows whether or not the chart has the focus, as the web's stays on blur. "No pin on touch" holds where GPUI names a tap (`ClickEvent::Touch`), which never pins; GPUI 0.3.16 delivers a tap on Linux as a mouse press (where a touch screen reaches the app at all: its Wayland client binds no touch device), so such a tap pins like a click until GPUI tells taps apart. The scheduled days and their keys apply to the account page's Balance chart, the only chart in the app that marks them (the Overview draws Net worth and Spending, and reads the balance forecast only for Coming up's lines). The desktop suite checks snapping and pointer pinning with a real (virtual) pointer on Sway only; the other desktops have no pointer the suite can drive, and the same paths run in-process on every build | Issue #36 (owner's pilot feedback, 2026-12-16, adopted together with the web in server decision 379): "go ahead with the recommendations"; "Add desktop-suite checks for snapping, pinning, the keys and Orca". L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse." |
| L50 | Search every account is the app's own page (the web's Transactions page is out of the beta): one query field and the matching transactions across every account in the register's row style with an Account column, read a page at a time and live. The field has the focus when the page opens without a query (the palette's "Search…", a new command without a key: the palette is its key, the sidebar's field its pointer path); Enter in the field searches at once and moves to the results; in the results j/k, the arrows, Page Up/Down, Home and End move, Enter or a click opens, Esc or `/` returns to the field, `a`/`c` ask about the focused result. A result opens its account's register at that transaction, selected: the rows dated after its day are counted (one read with `start` the next day and `limit=1`), the register scrolls to that offset and searches that page and, while the day continues, the next (up to three pages); failing that it shows the register filtered to the row's day, as a chart day does. An answer's transaction chip uses the same path. A click opens a result at once (the register's click only selects, L47), since a result has no menu here. **Beta cuts** on this page: every filter beyond the query (Account and posting accounts, Category, Status, Start and End dates, Needs review with its count, the payee tag), bulk actions (selecting several results with Shift+J/K or Shift-click, to ask about them together), and the row's own editing and Add transaction, which the register the result opens has; without a query the page lists nothing (the newest-first list of every transaction is the Transactions page's, out with L10) | Issue #37, adopted by the owner on 2026-12-16 ("go ahead with the recommendations"): "a simple in-app list of results across all accounts … Enter or a click opens the transaction in its account's register, scrolled to and selected … keyboard first: arrows, Enter, and Esc back to the field. Filters beyond the query, and bulk actions, are out of the beta." The row's editing and Add transaction left to the register follow from the adopted simple list; for the owner to confirm |
| L51 | The split card's keyboard path and speech. The card opens while a split row has the keyboard focus in its list (j/k, Tab, a screen reader's focus), as the web's card opens when its cell takes the focus, but not on the row the register put the focus on as it opened (it opens on its first row) until the person moves; Esc closes it until the focus moves to another row; the pointer opens it after resting 300 ms on the split's cell (the web's delay) and it stays while the pointer is on the cell or the card. The card is visual only, as on the web, so a screen reader hears it once: the row's accessible name carries the card in words, groups and subtotals included ("Groceries +1. Split into 2 lines: Income plus $30.00: Refunds plus $30.00; Expenses minus $130.00: Groceries minus $130.00; Paid from Everyday Checking minus $100.00"), where the web's hidden text lists the lines alone. Coming up reads a planned row's schedule when the row arrives (and again when its date moves), so the anchor is ready when the row is focused; the web reads it when asked | L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse."; the #31 merge note (2026-12-16): "on hover, and from the keyboard … an Orca check"; §10: Orca is the reference screen reader |
| L52 | Text columns sized from the UI font. A column that must show a date or an amount on one line (the register's and Search every account's date and amount, the register's balance, the Overview's date and amount, the Accounts list's balance, Bills & income's amount and next due, and the occurrences' dates and amount) is as wide as the widest such text shaped by GPUI's text system in the UI font and size it is drawn with (every month's date with a two-digit day, six figures for an amount, seven for a balance), cached per font family, size and weight, and never narrower than its earlier fixed width, so the layout stays as approved wherever the font fits it; a larger amount or balance widens its own cell (the payee or the name gives way) rather than drawing over its neighbour, and a column's head takes the same width. Columns of words (category, account) keep their widths where there is room and otherwise give way down to a least width (80 px for a category, 60 px for a result's account) before the row would run past its list; their words end in an ellipsis, whole in a tooltip and, as before, in the row's accessible name. The rows take the narrow or whole layout the column heads chose, so the two always agree; when a width change calls for the other layout, the list is drawn again on the next frame. The register leaves out the balance and History when its list is narrower than its columns need (replacing L47's 820 px, which pushed ⋯ out of view in between); Search every account at 820 px or what its columns need. With `PURSER_REPORT` set, the first three rows of the register and of the results report their cells' bounds (`row_cells`) for the desktop suite and the in-process tests. A list narrower than the narrow row (about 500 px in a monospace font: a window about 790 px wide, since the agent panel lies over the page rather than dock beside a register narrower than that row, L55) still runs past its edge, as it did before; fitting it needs another row layout, for the owner | Issue #49 (owner's pilot feedback, 2026-12-16, Omarchy with JetBrains Mono, a category drawn over the amount and every date on two lines): "can you fix this overlap"; §7: Omarchy's monospace font for the whole UI. Measuring from the font, not a wider fixed width, because the UI font and size are the person's (L3) |
| L53 | The live check times its writes against an idle server, and a late update keeps the agent's name. The suite's server is one Purser process: a read the app made as a page opened is still running when a write lands, and the live re-reads wait behind it. The transfer candidates (`GET /matching/transfer-candidates`, which the register reads as it opens, as the web's does) take 7–18 s on the 50,000-row account. Since the columns check (#49) reopens the account page about 5 s before live's first write, that read held the register's re-read to 1.1–1.4 s, on main and on a quiet machine. The stub now counts the app's requests in flight (`/_suite/idle`) and logs each with its time, and each timed write waits until none has run for a second (the polled write too). The register's layout redraw (L52) was not the cause: a layout change reads no page, as an in-process test checks. In the app, a `changed` notice whose row the view does not hold yet is no longer dropped when its second runs out: it waits, with the agent's name, for the update that brings the row, until it is 5 s old (an agent's write announced at once and read back 1.3 s later lost its name) | Issue #55: "The app's log puts the time in waiting for the server's re-read of the register, not in drawing" and "The cause found and fixed (or shown to be elsewhere)"; coordinator for the owner (2026-12-17): "If the cause is not in the app (the suite, the stub, the server image), say so with evidence and fix it where it is"; the live check's own rule (#5): "let its full read finish first, so the timing below measures live delivery, not a page load" |
| L54 | The sidebar's group headings are the accounts list's strongest line, changing L45's look for groups only: the heading (its fold arrow and the type's name) semibold, in the main text colour, at the accounts' size; its subtotal semibold in the main text colour, a negative one in the negative colour; every group but the first after "All accounts" starts 1rem (16px) below the row before it, under a 1px line in the border colour directly above the heading (the first keeps L45's 6px and has no line). Sub-groups (Investments' Brokerage, Retirement, Other) stay small, secondary and indented, so the levels read group, sub-group, account; row heights, widths, account rows, keys and speech are L45's. Linux-only: the web's sidebar is unchanged. The suite's server has one account, so the desktop suite's sidebar check restarts the app on its own synthetic accounts for its screenshot reference | Issue #51 (owner's pilot feedback, 2026-12-16): "the density on the left side panel is better, but I think the categories need to stand out stronger, between sections. Credit Cards, for example." On the issue's recommendation (semibold, main colour, accounts' size; semibold subtotal; a divider and 1rem before each group): "agree, Go ahead." The look approved by the owner from the PR's before-and-after screenshots (2026-12-17): "approved" |
| L55 | The account page has one scroll region, the register, with its own scroll bar (`gpui-component`'s, shown as the theme shows scroll bars); the wheel anywhere over it and every key move only it. Fixed above it: the header (name, facts, Sync now, Show chart / Hide chart), the summary band, the chart, the tabs, the filters and search row with what opens under them (the search help, Add transaction's form, the saved, Not cleared and "Showing ⟨day⟩" lines) and the column heads; fixed below it: Not cleared's total and the footer. The chart folds by its header button or `g` ("Show or hide the chart" in the palette and the `?` list; `c` is Have it change, so `g` for graph); the choice is remembered for every account in `$XDG_CONFIG_HOME/purser-desktop/account-page.toml`, as L31 keeps the Accounts list's folds. Until the person shows or hides it on the page, the chart folds whenever showing it would leave the register fewer than **8 rows**, and comes back at 8½ (so a window at the edge does not fold and unfold it); the rule measures the drawn layout, not a fixed window height, so it holds at any font size and scale (with the in-process test platform's fonts the edge is a window about 1,350 px high, so GNOME's 1216 px suite window starts folded and shows about 14 rows). The Add form and the search help taking room for a while do not fold it. A window too short for the fixed parts and three register rows lets the parts above the register scroll on their own, beside it and never around it, so every control stays reachable (#38); there the chart (shown, or taking the focus), the search and date fields (taking the focus), Add transaction and `/` bring their part into view, and the parts' buttons take a screen reader's press out of view (`ui::on_press`). Shown while the register has the focus, the chart leaves the focus there; Orca reads the chart as it appears (its plot announces its selected day, as on any page that opens with a chart). No other page nests one scroll region in another: the Overview, Search, Bills & income, Needs attention and the Accounts list each have one, and the side sheets lie beside it. The web keeps its single document scroll: the layout is per platform, the data and controls are the same. **The agent panel beside the register:** docked, the panel must leave the register its narrowest complete row: the compact row L52 allows (no balance or History, the category given way to its least width, with the cleared mark), from L52's measured columns, the same for every page so the panel keeps its mode from page to page. Where docking it would leave less, it lies over the page instead: it slides in from the right (no slide with reduced motion), lies at the window's right edge over the page, below the agent bar (whose Hide panel stays in reach), and the page keeps its full width under it; Esc (from the panel or the page, once the page's own Esc has nothing to close), `Ctrl+.` or Hide panel closes it, and a press on the page leaves it open. The agent's done cards keep to the page's side of it. Where there is room, it docks as before (beside a compact register where the whole row does not fit), and Esc leaves a docked panel alone. Until the person opens or closes the panel (or an answer opens it), it is open where it docks and closed where it would lie over the page, so a narrow window does not open with part of its first page hidden; once chosen, an open panel docks or lies over the page as the window allows. With the suite's fonts the compact row is 505 px (519 in JetBrains Mono) and the edge a window about 1,160 px wide (1,175), so every suite desktop docks it; Sway's narrow floating window in the suite lays it over the page. Linux only: the web keeps its own layout | Issue #50, the owner's pilot feedback (2026-12-16): "the scrolling is also very strange, the individual panes for the registry and the rest of the account page, make it behave strange", agreeing ("agree") to: "Fixed at the top: the header (name and balance band), the chart, the tabs, the filters and search row, and the column heads. The register fills the rest of the window … Fixed at the bottom: the footer … The chart folds … The choice is remembered across restarts. In a short window the chart starts folded … Pick the threshold so the register shows at least about 8 rows, and record it. The keys no longer move the page." The key's letter and the three-row floor with its fallback are this build's choices. The agent panel's rule: the owner approved ("agree, go ahead", 2026-12-17, through the coordinator) "when docking the agent panel beside the page would leave the register narrower than one full register row (the font-measured RowWidths minimum from #52), the panel overlays the page instead: it slides in from the right over the page, the page keeps its full width under it, and Esc or the panel key closes it. When there is room, it docks as today. Linux-only layout; the web keeps its own", keeping the chart's rule as it is (folds below 8 rows, `g` toggles, remembered). The coordinator's decisions (2026-12-17), not the owner's: the full register row is the narrowest complete one, the compact row, which matches the approval's "too narrow for both the panel and a full register row" and keeps the panel docked in more windows, as the agent-first product wants; one width for every page; and the panel closed at launch where it would cover the page, then the person's choice holding while the app runs |
| L56 | Register reads between visits (issue #33). The first read of a register (each new set of filters) is 50 rows, and the rest of its first page is the next read, the 50 rows staying shown meanwhile; later pages stay 200 rows (amends L46's first read). The lists every account page uses (`/clock`, `/categories`, `/accounts?include_balances=true&include_hidden=true`, `/connections`, `/categorize/status`, `/matching/proposed`) are watched once for the app through `reads` and kept live, not read on every visit; signing out or into another server forgets them. The transfer candidates are read with `account=` (only the pairs with a row on this account, as the web's register asks) and after the register's first rows, once per visit and again after the person's own write. A page that closes with no filter set keeps its register's first two pages (400 rows) in memory, never on disk, for the last 5 accounts; the account's next visit shows them at once (`register_loaded` with `kept`), reads its first page again and glows the rows that changed meanwhile, as a live update does, then subscribes as a first visit does. The register's redraw on the next frame (L52) holds the page weakly, so a closed page lets go of its live subscriptions and keeps its register at once, not only once the window draws again | Issue #33's proposal ("Keep the register between visits … Show them at once, then read the first page again in the background and merge it with the existing glow"; "Read the global lists once for the app: through `reads::watch`, kept live"; "Make the first read smaller: 50 rows, then 200-row pages"), scheduled in the owner-approved 2026-12-18 round: "Do the client parts now (account= or no candidate read once #1491 lands, global lists read once, 50-row first page, keep the last accounts' pages)". The counts (two pages, five accounts) are this build's choice: what a reopened register shows and reads ahead, and memory bounded at 2,000 rows. The optional prefetch on sidebar focus is not built |
| L57 | The Balance card's footnote sentences become the web's legend (purser#1490, server decision 416): Balance or Amount owed, Forecast · N scheduled or No scheduled transactions, Estimate range when banded, N matches to confirm when one waits (it opens Needs attention, by Enter, Space, a click or a screen reader's press), only with the forecast on; Could dip is its own warning line; the open schedule suggestions (every account's) are no longer said here; the day card ends with "Click to see it in the register" and the chart's name with "Select a day to see it in the register." Each key and the Could dip line is a tab stop that explains itself with the web's words: its tooltip under the pointer, a small card under it while it holds the keyboard focus (GPUI's tooltip shows on hover only) and its accessible description (`ui::hinted`, which the header's type icon uses too). The Linux chart draws no "Starting value plus money added" line, so its key is not shown | Owner (charts rule, 2026-12-18 round): "only necessary details, preferring legends"; pdl #63: "the Balance card's notes become the same legend (chart kit), only necessary details"; decision 210: tooltips on hover and keyboard focus. The focus card is this build's way to give the keyboard what the web's focus tooltip gives (L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse.") |
| L58 | The account page's header says only what is set (purser#1489, server decision 415): the type's icon (the Accounts list's) before the name names the type ("Checking account", "Credit card", an asset's kind) on hover, while focused and to a screen reader, in place of the type's words; labelled fields replace the facts line: Synced through and Last synced ("Dec 18, 2026, 6:02 AM · 5 minutes ago", in the desktop's time zone as L30, the relative words alone where no zone can be read; "Not synced yet" before the first fetch), or Transactions: Entered by hand; a brokerage account's Holdings from; Minimum balance only when set ("no minimum balance set" is gone); a card's Statement closes: Day N. Changing an account's type (Account options › Account type…) stays in the web until the app has Account options (L10) | pdl #63: "the type icon in the header with a tooltip on hover/focus (the icons the Accounts list uses); "Synced through" / "Last synced" fields; drop "no minimum balance set" and the type words. Account type editing stays in the web until Linux has Account options"; coordinator for the owner (2026-12-18): "Type editing stays web-only (no Account options on Linux)" |
| L59 | Bills & income: a row's own actions are one "⋯" menu at the row's end, the register's row menu (L47), on the server's decision 418 (purser#1498). A schedule row's ⋯ ("More actions for ⟨name⟩") offers Show occurrences / Hide occurrences, Edit…, Pause or Resume, and End… (an ended row: only its occurrences); an expected occurrence's ⋯ ("More actions for ⟨name⟩, ⟨date⟩") offers Enter, Override…, Statement… (a card payment), Reset (an override), Update evidence… / Hide evidence, and Skip. The register's rule in both apps: actions go in the ⋯ menu, information stays on the row. Update evidence… is an action (it opens its form under the occurrence); the certainty, what the estimate is based on, is information, so it stays on the row as a disclosure, its badge a button that shows or hides its details ("▸ Estimate", spoken "Estimate, collapsed"), as the web shows it. End… and Skip follow a separator in the destructive style; End keeps its dialog (starting on Cancel) and Skip gets no new one. The hints that sat on Statement, Reset and Skip are their items' tooltips and accessible descriptions; Show occurrences and Edit… show their keys (`o`, `e`). Enter on a row, or the ⋯ button, opens the menu on its first item (Enter no longer opens the form: the row's name and `e` do); j/k and the arrows move round it, Home and End go to its ends, Enter chooses, Esc or a press outside closes it, and the focus goes back to the row; while it is open the page's letter keys wait. Override…, Statement… and Update evidence… open their form under the occurrence as before, with the focus in its first field; Save, Cancel or Esc close it and the focus goes back to the occurrence's row, where the web gives it to the ⋯ button (the Linux list's focus is the row). Not changed: the forms' own Save and Cancel, the page's buttons (New scheduled transaction, Detect now), Needs attention's cards (L33). Amends L35 (Enter, and the row buttons it lists) | The owner, 2026-12-18: "on the Bills & income page -- the buttons should be a single pull down menu, with the "..." like on the register. apply consistently." purser#1498 states the rule and pdl #63 asks for the same menu here, "opened with the pointer or from the keyboard (the register's row-menu key), forms open inline as the register's do". Enter opening the menu is the register's key (L47) applied consistently; the item words and the focus going back to the row are this build's choices. Update evidence in the menu and the certainty on the row: coordinator for the owner (2026-12-18), "apply the register's rule in both apps — actions go in the ⋯ menu, information stays on the row. So "Update evidence…" is a menu item (opens its form inline), and Certainty (what the estimate is based on: information) stays a disclosure on the row, as the web shows it" |
| L60 | How a row got its category, and who linked a transfer, are in its History, not tags (purser#1484, server decision 410): the register and Search every account no longer show the category's source (by a rule, automatic, by AI, manual, schedule) or "auto-linked", and no longer ask for `with_category_provenance` (the server fills `category_source` on a pending bank row without it, for Confirm category). History shows the server's words, which now name the rule, the rename and the reason, with nothing to change in the app | pdl #63: "remove the category-provenance tags (`provenance()` in `register/rows.rs`) and `auto-linked`; History shows the server's new wording" |
| L61 | A scheduled row shows the schedule's calendar icon before its payee (purser#1485, server decision 411), in the register, Search every account and the Overview's Recent transactions: its explainer ("Paid ⟨schedule⟩ (⟨cadence⟩)" or "Expected from ⟨schedule⟩ (⟨cadence⟩)"; what the row is to it, or "You edited this occurrence: the schedule's changes leave it alone." on a pinned occurrence; "Click to open the schedule.") is its tooltip, a card under the icon while the row holds the keyboard focus and shows no other card (a split card or a recommendation's preview), and part of the row's spoken name. A click on it opens the schedule's form on Bills & income (L35's link), as the row's menu item "Open schedule" does from the keyboard (the row, not the icon, is the list's focus). The "scheduled" words under the payee and the "pinned" tag are gone | pdl #63: "icon before the payee from the row's `schedule`; tooltip on hover and keyboard focus; accessible name; `pinned` into the tooltip"; the menu item and the focus card are this build's way to give the keyboard the web's focusable link (L4: "Being keyboard friendly is a first design choice for linux. But we also support mouse.") |
| L62 | Recommended split, Recommended transfer and Recommended match in the Category cell (purser#1486, server decision 412), in the web's words, with its previews: a split's lines grouped as the split card groups them, the total equal to the row, "Copied from your ⟨date⟩ split of ⟨payee⟩ (⟨amount⟩)" or "Copied from the schedule ⟨name⟩", "Click to accept, edit or say no."; a transfer's other account, its row's date, its bank text and amount; a match's schedule or entry, date, amount, category or lines and difference. A preview opens on hover (after the split card's 300 ms) and while the row holds the keyboard focus (the split card's rules, L51: Esc closes it until the focus moves), and the row's spoken name and the chip carry it in words. The match's and the transfer's chips are words (not controls); their decisions stay buttons. The recommended split's chip is a button, and the row's menu has "Recommended split…": the card's panel is out of the beta in the register (L48), so both open Needs attention on its split cards, where Split like this, Reject and the lines are. The "Split like last time?" tag is gone; the server offers no split while a match is proposed. Needs attention's cards keep their own layout (a split card already lists its lines); their buttons' previews are not built here | pdl #63: "\"Recommended split / match / transfer\" chips in the Category cell; the preview opens on hover and when the focused row has one (keyboard first), Enter opens the card, Esc closes". Enter stays the row's menu (L47), where "Recommended split…" opens it; opening it on Needs attention is this build's choice, for the owner to confirm |
| L63 | A register row's Recommended transfer is its own open card (purser#1491, server decision 417): the rows carry `transfer_card`, and the account page no longer reads `GET /matching/transfer-candidates` (amends L56's `account=` read, which goes). A pair a person's save just answered (`transfer_candidates`, decision 242) stays the row's recommendation, as the web keeps it, until the row's card exists (for the page's visit). A one-sided bank row with no recommendation offers "Find transfer…" in its menu, which reads that row's pairs over its whole history (`?transaction=<id>`) only when chosen and lists them in the side sheet (L47), each in the recommendation's words with Link transfer… (the Link transfer sheet, as from the row's card) and Not a transfer; with none, the sheet says so. Linking or rejecting a pair takes it off the row at once. "Find transfer" (no dots) stays the manual transfer's bank-row search | Coordinator for the owner (2026-12-19, D8 approved 2026-12-18): "stop reading /matching/transfer-candidates on the account page; the row's card drives Recommended transfer; "Find transfer…" in the row menu for a one-sided bank row with no card reads ?transaction=<id>; keep a just-entered row's save answer as its recommendation, decision 242, as the web does"; server decision 417: "older rows use Find transfer… from the row menu" |
| L64 | Memo (purser#1487, server decision 413): a row's second line is the person's (or an agent's) own memo, never the bank's text, in the register, Search every account and the Overview's Recent transactions; a transfer shows its payee and memo under "Transfer to X". The bank's text is read in the row's History, after Created, as the web words it ("Bank text" from the feed, "Imported text" from a file, "Text entered" for an older manual transaction's description; none for rows Purser made). Add transaction and the manual transaction's Edit sheet have a Memo field in place of Description and send `memo`, never `description` (the server refuses it on manual writes). The search field and its "?" list say "bank text" where they said "description" | pdl #63: "second line shows the memo only; memo in the row editor and the manual-transaction form; History shows bank text"; coordinator for the owner (2026-12-19): "rows show the memo as the only second line; add/edit forms send `memo`, never `description` — the server now refuses `description` on manual writes; History shows the server's bank text" |
| L65 | Every posted or pending row the Edit sheet does not open (a bank row, a posted manual transaction) takes a memo from its menu: "Memo…" opens one field in the side sheet (L47), Save writes it alone (`PUT /transactions/{id}/memo`: no correction, no review, even on a posted row; empty removes it), and Esc cancels. The web sets it in Edit transaction…, which is out of the beta here (L48) | Server decision 413: "add or change a memo on any transaction … (no correction is made, even on a posted row)"; without it a Linux user could set a memo only on a manual transaction before its bank row; the single field is this build's choice, as the web's memo-only change saves with `PUT …/memo` |

## 14a. Needs attention (issue #10)

The web page (server main, `pages/NeedsAttention.tsx` and the components it draws with) is the
reference. The summary (`GET /attention/summary`) names the types, their words, levels and
counts; the page shows the types with something in them (and those shown before, so a decided
card keeps its Undo), problems and decisions first, then Recommendations and Done for you under
their level's title. The page subscribes to every read it shows (`/live`); a write made here
reads them again at once, and the unfiltered summary sets the sidebar's count.

**Parity checklist** (every control of the web page; keys per L33, out of the beta per L34):

| Web control | Here |
|---|---|
| Type chips by level (All, each type with its count; quiet levels titled) | Toggle buttons |
| Account select, Suggestion order select (shown with suggestion cards) | Selects |
| Bills & income (header link) | Button |
| Retry attention checks; a type's Retry; Retry suggestions | Buttons |
| Dismiss all (Recommended scheduled transactions, Category rules) with its confirmation | Button and panel |
| Late bill: Find payment / deposit / transfer (list, Search more dates, compare, Link this …, Back to the list, Cancel) | Button and panel |
| Late bill: Mark paid / received, Record transfer (amount, date) | Button and panel with fields |
| Late bill: Change expected date (Today, Tomorrow, In one week, Choose date) | Button and panel |
| Late bill: More → Skip this payment / Cancel planned payment (Keep it), Edit schedule, Remind me tomorrow | Buttons (L33); Edit schedule opens the schedule's form on Bills & income (L35) |
| Late bill name, Edit entry | Enter / button: the account's page |
| Unmatched entry: Find transaction, Edit entry | Button and panel; button |
| What an action did, what settled a row meanwhile; Dismiss | Lines under the type's heading; button |
| Payment variation: Confirm, Not this one, Undo, Pick the right one; Within N% / Any amount / No thanks; Update the schedule / No thanks; Confirm N with small differences | Buttons, panel |
| Possible transfer: Link as transfer… (Link these automatically, Also link the earlier ones), Snooze 30d, Reject → Not a transfer / Cancel | Buttons, panel with checkboxes |
| Split entry match: Match to the split entry…, Snooze 30d, Not this one | Buttons, panel |
| Split entries to merge: Review (ticks, totals, Preview, Merge, link option), Cancel | Button, panel with checkboxes |
| Recommended schedule: evidence, Create scheduled transaction, Snooze 30d, Reject → Reject this one / Never for this payee / Cancel | Buttons, panel |
| Category rules (split, trade rule): Split like this / Create draft rule → Activate / Leave as draft, evidence, Snooze 30d, Reject → … | Buttons, panel |
| Bank sign change: Acknowledge | Button |
| Uncategorized, Reconciliation adjustments: Open in register (per account) | Button: the account's page |
| Other uncategorized transactions: Snooze 30d, Don't show this again, Undo | Buttons |
| Confirmed automatically: Send to review, Undo | Buttons |
| Bank connections, Rules to closed accounts | Said in words (L34) |
| Edit first, Edit & accept, Edit…; Inspect…, Details, Show them; Repair in Connections, Rules, feed settings, Adjust… | Out of the beta (L34) |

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
| Navigation | `nav.rs` (`Route`), `shell::navigate` | Routes exist only for pages in the app (L9). Pages call `shell::navigate(route, …)` |
| Pages | `pages/mod.rs` (`Page` trait, `open`), `pages/search.rs` (Search every account; its read and words in `search.rs`), `pages/register_row.rs` (a register row's cells, shared by the register and the search results), `pages/columns.rs` (column widths measured from the UI font, L52, and the `row_cells` layout probe), `pages/overview.rs` (the Overview; its reads and words in `overview/`), `pages/account/` (the account page and register), `pages/accounts.rs` (the Accounts list; its data in `accounts.rs`), `pages/bills/`, `pages/sync_now.rs` (Sync now for the Overview and the Accounts list) | The page area; `pages/mod.rs` lists the steps to add or build a page. `Page::run_command` takes a page command the shell received while the focus was outside the page (`/` searches the register, `n`, Sync now) |
| Register | `register/` (UI-free: `wire` reads, `views`, `window` paged reads (the 50-row first read and the window a closed page keeps), `locate` (finding a row past the held pages), `rows`, `category`, `forms`, `layout` (the chart's remembered fold and the short-window rule, L55), `words`, `synthetic`), `pages/account/` (the page: `mod.rs` state and reads, `view.rs` drawing, `shared.rs` the lists every account page shares and the kept registers, L56) | `register::Backend` sends the page's requests to the grant or the synthetic stand-in; `register::rows::view` says what a row shows and offers; `Page::open_transaction` (and `shell::open_transaction` from another page) opens an account's register at any transaction, selected |
| Split card | `splits.rs` (UI-free: the cell's words, the card's groups, subtotals, shares and total, the card in words), `pages/split_card.rs` (drawing; `SplitCards` keeps which card is open by pointer or keyboard and where its cell was drawn) | A page with split rows wraps the split's cell in `SplitCards::trigger`, adds `SplitCards::overlay` beside it, calls `SplitCards::sync` as it draws with the focused split row, and lets Esc call `SplitCards::dismiss` first (L44, L51) |
| Row editor | `pages/editor.rs` | `CategoryPicker` (the category choice; options from `register::category::options`) and `SplitEditor` (lines that add up; emits Save, Unsplit, Cancel and writes nothing): what another page opens to edit a transaction's category or lines (#26) |
| Bills & income | `bills/` (UI-free: `api` reads, `cadence`, `rows`, `form`, `glow`, `synthetic`), `pages/bills/` (the page, `occurrences`, the rows' ⋯ `menu`, the form's `sheet`, `widgets::Choice`) | `bills::Backend` sends a page's requests to the grant or to the synthetic stand-in (one code path); `pages::bills::agent_anchor`/`agent_ask` are the page's one seam to the agent panel |
| Agent seam | `shell/agent_panel.rs` | `agent_panel::ask(kind, anchors, …)` opens the Ask popover on the anchors (server kinds: transaction, account, page…), enters pick mode with none, or shows the connect steps before any agent was heard from; pages call `take_pick` when an item is opened, return the selected rows from `Page::anchors`, select a reference chip's row in `Page::reveal`, re-read named rows and glow them through `live::glow` in `Page::entities_changed`, and show `AgentStore::pins` |
| Agent integration | `agent/` (UI-free: `api`, `words`, `markdown`, `time`, `fake`), `agent/store.rs`, `shell/agent_bar.rs`, `shell/ask.rs`, `shell/agent_panel.rs`, `shell/agent_cards.rs`, `shell/agent_view.rs` | The `AgentStore` entity holds the summary, settings, threads, open thread, followed change requests and pins, all watched through `reads`; views read it. `agent::fake` is an in-memory server with a scripted agent (synthetic data, tests; `PURSER_SYNTHETIC_AGENT=1` connects it) |
| Reads | `reads.rs` | `reads::watch(path, on_body, cx)`: a REST GET's body now and on change; `reads::refresh(path)` after the person's own write. Its source is the live client when signed in (`agent::store` installs `reads::LiveReads`), else polling (30 s); `reads::set_source` swaps it |
| Live updates | `live/` (`protocol`, `registry`, `driver`, `glow` are UI-free; `mod.rs` is the GPUI `LiveHub`) | `live::subscribe(cx, name, path, query)` returns a guard (drop it to unsubscribe); `cx.subscribe(&live::hub(cx), …)` hears `LiveEvent::Answer` (the REST status and body) and `LiveEvent::Changed` (row notices); `live::glow` merges a register update and keeps a view's glows |
| Status line | `shell/status_line.rs` | Live state (#5), server, the signed-in user and certificate trust (#4, #34), bank feeds (#5/#9), agent presence (`agent_bar::presence_words`), the page's key hints (`Page::hints`) and All keys |
| Session | `shell/state.rs` (`AppState`), `model.rs` | The server and the signed-in user (the status line's), account groups with exact decimal subtotals, the Needs attention count, the Connect step |
| Server access | `grant.rs` (`AppState::api`), `net.rs` | `api.get_json(path)` / `get_list` (refresh and the 401 retry are inside); a read's error goes to `AppState::request_failed`, which acts on a revoked grant or a changed identity. `Grant::watch` and `Grant::unauthorized` are the `/live` socket's (§3 item 5) |
| Connect screen | `shell/connect_screen.rs`, `connect.rs`, `auth.rs`, `tls.rs`, `pairing.rs`, `secrets.rs`, `instance.rs`, `version.rs` | §3 |
| Needs attention | `attention/` (`wire`, `words`, `model` with `model::preview` for the Overview's card, `synthetic` are UI-free), `pages/attention.rs` (`AttentionPage::preview` is the Overview's card) | The model holds the reads, what is open and decided, and returns the cards to draw and the effects of each action (a read, a write, going to a page); the page runs them. `Grant::send_json` is the write path (POST, PATCH; the status and body come back whatever the status). `commands::ItemAction(n)` is the number keys |
| Events | `report.rs` | `report::event(cx, …)`: the JSON-lines log the desktop suite reads (`PURSER_REPORT`) |
| Charts | `charts/` (`mod.rs` shows how to put one on a page) | `ChartView::new(Request::…, state, cx)`: the read, drawing, keys, pointer, summary, hover card and anchor; the page subscribes to `ChartEvent::Opened` and asks the chart for `anchor` |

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
(`pages::bills::widgets::Opt` renders a label with its words). The in-process tests'
`simulate_keystrokes` sends key presses only, and a focused button activates on release: send
both to press one (`app/tests/bills.rs`, `press`).
