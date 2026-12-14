# Security

## Reporting a vulnerability

Please report vulnerabilities privately: open a
[GitHub security advisory](https://docs.github.com/en/code-security/security-advisories/guidance-on-reporting-and-writing-information-about-vulnerabilities/privately-reporting-a-security-vulnerability)
on the repository (Security → Report a vulnerability) instead of a public
issue. Include the affected version or commit, steps to reproduce and the
impact you expect. We aim to acknowledge reports within a few days and will
credit you in the release notes unless you prefer otherwise.

## Threat model (summary)

Planio is a multi-tenant server: anyone can sign up and gets their own
workspace, so **every other signed-in user is a potential attacker**. What
we protect:

| Asset | Protection |
|---|---|
| Workspace data (projects, tasks, comments, files, messages) | Workspace membership and roles checked on every read and write. Generated reads filter rows in SQL (`planio_workspace_member`, `planio_project_visible`, `planio_task_visible`, `planio_teammate_visible`; migrations 0008 and 0016). Private projects are visible only to their members. Guests see only the projects they were added to. |
| Accounts | Argon2id passwords. Optional TOTP second factor with recovery codes. SSO through OpenID Connect. Sign-in email changes need the password (and a 2FA code). |
| Sessions | 15-minute JWT access token. 30-day refresh session stored hashed. HttpOnly cookies: access `SameSite=Lax`, refresh `SameSite=Strict`, `Secure` in production. |
| API tokens and OAuth | Stored as SHA-256 hashes and compared in constant time. Scopes are enforced. Only browser sessions can manage tokens and account security. |
| Secrets at rest | TOTP keys are encrypted with XChaCha20-Poly1305, using a key derived from `AUTH_SECRET`. Recovery codes, trusted-device tokens and SSO states are stored as SHA-256 hashes. Data exports never contain `*hash*` or `secret` columns. |
| Accountability | Append-only audit log, retained for `AUDIT_RETENTION_DAYS` (default 365). |

Out of scope / assumptions:
- The operator controls the server, the database and `AUTH_SECRET`.
- TLS is terminated in front of Planio. Set `APP_ENV=production` for `Secure` cookies and `PUBLIC_URL` for absolute links.
- Set `TRUST_PROXY_HEADERS=1` only behind a proxy that overwrites `X-Forwarded-For`.

## Two-factor authentication (TOTP)

**Setting it up.** Users turn it on in **Settings → Account & security → Two-factor authentication**:
1. They scan the QR code (or type the base32 key) into any RFC 6238 app (HMAC-SHA1, 6 digits, 30 s).
2. They confirm with a first code.
3. They save the **10 one-time recovery codes**: download them, or regenerate them later with a current code.

Turning 2FA off needs the password and a code.

**Logging in.**
1. After the password (or SSO), the server returns a signed, 10-minute "2FA pending" state: the `planio_2fa` cookie, plus a `challenge` for JSON clients.
2. The user then posts a TOTP or recovery code to `/api/auth/login/2fa`. The `/login/2fa` page does this, and it works without JavaScript.
3. "Remember this device" sets a 30-day `planio_trusted_device` cookie. Only its hash is stored, and Settings can forget all remembered devices.

The rules for codes:
- Each time step is accepted only once (replay protection), with ±1 step of clock skew.
- Recovery codes work once.
- 5 wrong codes in 15 minutes lock the second step for that window.

**Requiring it for a workspace.** Admins can require 2FA in **Admin Console → Security**, with a grace period of 0–90 days (7 by default):
- During the grace period, members without 2FA are sent to a setup step at log-in and can skip it.
- After it, they must set it up to sign in, and session refresh is refused, so existing sessions end within 15 minutes.

WebAuthn / passkeys are not implemented yet.

## Single sign-on (OpenID Connect)

Each provider shows on the login and sign-up pages only when its variables are set:

| Provider | Variables | Notes |
|---|---|---|
| Google | `GOOGLE_OIDC_CLIENT_ID`, `GOOGLE_OIDC_CLIENT_SECRET` | Google Cloud console → Credentials → OAuth client (Web application). |
| Microsoft | `MICROSOFT_OIDC_CLIENT_ID`, `MICROSOFT_OIDC_CLIENT_SECRET`, optional `MICROSOFT_OIDC_TENANT` (default `organizations`; also `common`, `consumers` or a tenant id) | Entra ID app registration (Web platform). Microsoft's `email` claim is not verified by default, so accounts are matched by email only when the token carries `xms_edov=true`. Add the `xms_edov` optional claim, or users link Microsoft from Settings. |
| Any OIDC issuer (Okta, Auth0, Keycloak, Entra tenant…) | `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, optional `OIDC_DISPLAY_NAME` | Uses discovery (`<issuer>/.well-known/openid-configuration`). |

**Redirect URI.** Register `<PUBLIC_URL>/auth/sso/<google|microsoft|oidc>/callback` with the provider. Request the scopes `openid email profile`. Use the client-secret auth method (`client_secret_post`).

**The flow.** Authorization code with PKCE S256, `state` and `nonce`:
- The state is stored hashed, used once, expires after 10 minutes, and is bound to the browser by the `planio_sso` cookie, which prevents login CSRF.
- Linking from Settings must be a POST from a signed-in session.

**ID token validation.**
- The signature is checked against the issuer's JWKS, cached for an hour and refetched at most once a minute when a token names an unknown key.
- Only asymmetric algorithms are accepted.
- `iss` must match, including Microsoft's multi-tenant `{tenantid}`.
- `aud` must contain the client id, and `azp` is checked when there are several audiences.
- `exp` and `iat` are checked with 60 s leeway, and `nonce` must match.
- Discovery, token and JWKS URLs must use HTTPS, except loopback addresses during development.

**Account linking.**
1. An identity that is already linked signs in its account.
2. A signed-in user links a provider from Settings (Account & security → Sign-in methods).
3. Otherwise the email must be verified by the provider.
4. If an account with that email exists:
   - and it has a password, the user must log in with the password and link from Settings, so control of an IdP account can't take over a password account;
   - and it has no password (an invited placeholder), it is linked.
5. A new email creates the account and runs onboarding (a personal workspace).

Accounts created with SSO have no password. They can still create API tokens, and their 2FA (if on) is still asked after SSO.

**Requiring SSO for a domain.** In **Admin Console → Security**, an admin can require SSO for email domains:
- Members whose email is in such a domain can't log in with a password. API tokens keep working.
- An admin can only add their own email's domain, so a workspace can't lock out unrelated accounts.

**SAML 2.0** is not implemented. The maintained Rust crates (`samael`) depend on `xmlsec`/libxml2 C bindings, which we didn't want in the default build. Use an IdP's OIDC endpoint instead (every major IdP offers one).

## Audit log

`audit_events` is append-only:
- A trigger refuses updates and deletes.
- Only the retention purge, run hourly under an advisory lock, deletes events older than `AUDIT_RETENTION_DAYS`.

**What is recorded.**
- Sign-ins: successful (with method and second factor), failed, failed codes, SSO.
- Two-factor: enable, disable, recovery codes regenerated and used, devices forgotten.
- Account: password and email changes, session revokes, API token create/revoke, OAuth app revokes, account deletion.
- Workspace administration: role changes, members added or removed or leaving, invites created, revoked or accepted, workspace create/rename/delete/restore.
- Projects: privacy, archive and delete changes, member changes.
- Exports: project and My Tasks exports, data exports and their downloads.
- Security policy changes, guest expiry.

Each event carries:
- the actor, with their email snapshotted at the time;
- the target;
- the workspace;
- IP and user agent;
- metadata: the operation's arguments with passwords, codes and tokens removed.

**Where to read it.**
- Admins: **Admin Console → Audit log**, with filters, paging and CSV export.
- Everyone: their own **Security activity** in Settings.

## Data exports

- **Workspace export** (admins): a ZIP of JSON files plus the attachments, built in the background, downloadable by the requester for 7 days.
  - Other people's private projects that the admin isn't a member of are left out, because admin rights don't grant reading private projects anywhere in Planio.
  - Other areas add tables through `planio_core::repo::security::exports::register_extension`.
- **Download my data** (anyone, GDPR): profile, preferences, memberships, sessions, tokens (no secrets), identities, the tasks the user created or is assigned, their comments, likes and messages, and their security activity.

## Security review (2026-11)

Findings, and what was done:

| # | Finding | Status |
|---|---|---|
| 1 | **Generated reads didn't check workspace membership.** Any signed-in user could list every tenant's teammates (emails), workspaces, non-private projects, tasks, comments and files through `teammates`, `projects`, `tasks`, `node(id:)` and similar. | **Fixed.** The visibility functions now require membership, and the generator filters workspace-scoped tables and teammates (migration 0016, `scripts/gen_graphql.py` `VISIBILITY`). |
| 2 | `ensure_task_access` allowed any task not placed in a project, including subtasks, from another workspace. | **Fixed.** It walks the ancestor chain, and an unplaced task belongs only to its creator. |
| 3 | `updateTask` could relink other tenants' comments, files, likes and placements (`add*IDs`), set any parent, assignee or creator. `createTask`/`createProjectTask` accepted any `createdBy` or parent. | **Fixed.** Every referenced row must be the viewer's to change, the assignee must be a member, and the creator can't be changed or spoofed. |
| 4 | `updateProjectTask` / `updateTeammateTask` / `createTeammateTask` could point placements at foreign tasks, sections or teammates, which bypassed project privacy. | **Fixed.** The task, section and teammate are checked, and project writability is checked on the current and target project. |
| 5 | `createTag` / `updateTag` / `tagUpdated` (the reference implementation) had no membership checks. | **Fixed.** |
| 6 | Lookup tables (colors, priorities, activity types…), shared by all tenants, were writable by any workspace owner, which is every sign-up. | **Fixed.** Only instance admins can write them: `PLANIO_INSTANCE_ADMINS`, or the owners of the first workspace. |
| 7 | Email squatting. `createTeammate` could reserve anyone's email, and `updateMe`/`updateTeammate` changed the sign-in email without a password. | **Fixed.** Sign-up claims never-used placeholder teammates. Email changes go through `changeMyEmail` (password + 2FA, audited). |
| 8 | Open redirect through `?next=/%09/evil.com` (browsers strip tabs). | **Fixed.** Server and app refuse backslashes and control characters. |
| 9 | Guests saw every non-private project of the workspace. | **Fixed.** Guests see only projects they were added to, and no My Tasks-only tasks of others. Guest *writes* still follow the existing per-domain checks (see 12). |
| 10 | The subscription visibility filter ran with an empty viewer for request-scoped data (in-process subscriptions). | **Fixed.** The viewer is captured in `prepare_request`. |
| 11 | Revocation isn't immediate: a revoked session's access token works until it expires (≤ 15 min), and WebSocket subscriptions are authenticated once. | **Documented.** Left to the ops area (revocation list). |
| 12 | Guests can still create and edit tasks, sections and projects through domains that only check `ensure_member`. | **Open.** Needs a product decision ("read-mostly" vs. editors on their projects). |
| 13 | CSRF protection relies on `SameSite` cookies. `/api/graphql` accepts any content type, so a same-*site* sibling origin could forge requests. | **Open, low.** Recommendation: require `application/json` or an `Origin` check. Left to the ops area (security headers). |
| 14 | Login throttling is per process and per email, so it is a lockout vector and enumeration through timing (Argon2 is skipped for unknown emails). | **Open, low.** The ops area is moving rate limits to Postgres. |
| 15 | Calendar feed tokens are stored in plain text. When `PUBLIC_URL` is unset, some URLs are built from the `Host` header. | **Open, low.** Set `PUBLIC_URL` in production. |

Checked and fine:
- PAT and OAuth secret hashing, and constant-time compares.
- PKCE, exact `redirect_uri` match, and single-use codes in the OAuth server.
- Consent-page framing protection.
- Upload type detection and re-encoding.
- Download authorization and storage keys.
- JWT algorithm pinning.
- Cookie flags.

The tests in `crates/api/tests/security.rs` sample IDOR attempts against several domains, using another workspace's ids.
