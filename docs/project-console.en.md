# Cross-project console

[中文](project-console.md) | **English** | [Documentation](README.en.md)

An SQL service host with explicit `console:true` exposes a project selector and
operational overview in `/console`. Supply a user Bearer or use the configured
browser login. Credentials stay in page memory. Switching identity clears prior
project data, drafts and pending responses. Bearer requests omit cookies.

`GET /api/projects` lists only host-registered projects currently readable by the
caller. `GET /api/projects/overview` adds the existing redacted queue/quota
snapshots, marking unavailable snapshots explicitly. Authentication and each
membership are rechecked before publishing. No configuration paths, secrets,
prompts, private conversations or other users are returned.

The catalog grants no global administrator role. All writes still use the
existing project APIs and their independent permissions. Trusted host SDK/CLI
administration remains separate. With `console:false`, neither catalog route is
mounted. Shared browser login includes a manual refresh button with exact CSRF
and generation binding, no automatic refresh/retry, and cleared page state after
success; see [login details (Chinese)](login-service.md).

Limits remain 64 registered projects, 1000 queue jobs per snapshot, 3 seconds per
project read and 30 seconds per request. This is not an atomic cross-project or
cross-record snapshot and dispatches no models or services. SQL/HTTP tests and
`node tests/team_console.js` cover local authority and page behavior. The DOM
test does not certify production browsers, TLS, organization IdPs or a hosted
control plane.
