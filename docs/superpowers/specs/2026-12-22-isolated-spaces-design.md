# Isolated spaces (#10)

**Why:** work and personal logins stay apart, and developers can be two users at once.

## Behaviour (approved 2026-12-22)

- Existing spaces keep sharing one set of logins; nobody is logged out.
- A new space has its own logins. The command bar also offers "New space with shared logins".
  The choice is fixed when the space is created.
- Moving a tab to a space with other logins asks first, then reloads the page there.
- "Clear cookies and site data of this space" and "Delete this space" are in the command bar and
  ask first. In shared spaces the question names the other spaces that are affected.
- The hardening preferences apply to every space. If they cannot be applied, its pages do not open.
- Not in scope: a new-space dialog, a menu on spaces, switching a space between shared and
  separate, a sign in the sidebar, temporary (in-memory) spaces.

## Approaches

1. **One storage folder per space on disk (chosen):** logins survive a restart.
2. In-memory storage: simpler, but the user logs in again after every start.
3. One storage with cookies filtered per space: local storage, cache, service workers and
   permissions would still be shared.

## How

- `Space.storage: Option<String>` names a space's own storage; `None` uses the shared one,
  `State.shared_storage` (`None`: CEF's global context). An id instead of the issue's
  `isolated: bool`, because of clearing: CEF deletes cookies, but not local storage or IndexedDB.
  Clearing therefore gives the space a new, empty storage and deletes the old folder.
- A folder Chromium has open cannot be deleted safely. A marker file next to it is written at
  once, its cookies are deleted at once, and the folder goes when the browser quits, or at the
  next start after a crash. Only marked folders are ever deleted.
- The session file is untrusted: a storage id that is not a UUID, or that two spaces claim, is
  replaced by a new one. A damaged id never turns a separate space into a shared one.
- One CEF request context per storage, created with the space's first page. Popups inherit it.
