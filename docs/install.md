# Suvo for Linux: install and start

This is a beta for x86-64 Linux with an X11 or Wayland desktop (on Wayland it runs through
XWayland) and glibc 2.35 or newer. It is tested on Ubuntu 24.04. This file is also the `README.md`
in the archive.

## Install

Download `suvo-linux-x86_64.tar.xz` and `SHA256SUMS` into one folder, then:

```bash
sha256sum -c SHA256SUMS                               # must say: OK
sudo tar -xJf suvo-linux-x86_64.tar.xz -C /opt        # creates /opt/suvo
sudo chmod 4755 /opt/suvo/chrome-sandbox              # see "The sandbox"
/opt/suvo/menu-entry.sh                               # optional, without sudo: into your app menu
/opt/suvo/suvo
```

Start it as your normal user, never with `sudo`.

Uploading files and printing need `xdg-desktop-portal` with the backend of your desktop. GNOME, KDE Plasma and
most other desktops install it by default.

## App menu and default browser

`menu-entry.sh` adds Suvo with its icon to your app menu. After that you can choose it as your default
browser in the settings of your desktop, or with
`xdg-settings set default-web-browser suvo.desktop`. Links from other programs then open in the running
window. Suvo opens no local files: a double click on an HTML file only starts it. Run the script again if
you move the folder.

## The sandbox

Chromium keeps web pages in a sandbox. For it, Linux must either allow unprivileged user
namespaces, or `chrome-sandbox` must belong to root with mode 4755, as the commands above set it
up. Ubuntu since 23.10 blocks these namespaces for unknown programs, so there the `chmod` line is
required: without it Suvo stops at the start and says so in the terminal (`The SUID sandbox helper
binary was found, but is not configured correctly`).
On most other distributions Suvo also runs from any folder, without `sudo`:
`tar -xJf suvo-linux-x86_64.tar.xz && suvo/suvo`.

Do not start Suvo with `--no-sandbox`: every page could then reach your files.

## React, Vue and Redux DevTools

Suvo loads unpacked DevTools extensions in Developer mode. Their panels appear in DevTools (F12).

1. Get the extension's folder, the one with `manifest.json` in it. Either build it from its source, or
   copy it from a Chrome or Chromium that has it installed:
   `~/.config/google-chrome/Default/Extensions/<ID>/<version>` (`~/.config/chromium/…` for Chromium;
   `chrome://extensions` shows the ID in its developer mode). Copy it: Chrome deletes the folder when it
   updates the extension.
2. In Suvo, open Settings (Ctrl+,), choose "Developer", then "Add extension…" and the folder.
3. Restart Suvo.

Comments in `manifest.json` are not supported. Settings show which pages an extension can read and change. DevTools extensions need every page, in every
space, so add only ones you trust. They are not updated on their own, and their toolbar buttons and
popups do not exist in Suvo. Removing one takes effect at the next start too.

## Update and remove

There is no automatic update. Suvo tells you when its Chromium is older than 60 days, and when there
is a new version if you turn on "New versions" in the settings. To update,
delete `/opt/suvo` and install the new archive the same way; your profile stays.

Your profile is `~/.local/share/suvo` (`$XDG_DATA_HOME/suvo` if that is set). To remove Suvo, run
`/opt/suvo/menu-entry.sh --remove` and delete `/opt/suvo`, and the profile too if you no longer want your
tabs, bookmarks and logins.

## Known limits of the beta

- Videos that a site offers only as H.264 or AAC do not play.
- Location and sharing the screen are refused for every site. Camera and microphone work, but not for a
  call embedded from another site.
- Notifications come only from sites open in a tab. A click on one shows its tab, except for sites
  whose service worker shows it. Its button "Settings" does nothing: the sites are in Suvo's own settings.
- No phishing warnings: Google Safe Browsing is off, because it contacts Google.
- Extensions only for DevTools (see above), no sync, no import from other browsers.
- Uploading a whole folder does not work yet. Files can be dropped into a page, but no folders and only
  about 40 at once.
- Files whose names are not valid UTF-8 cannot be uploaded.
- The interface is in English.
- Closing a tab cancels the downloads it started.
- Behind the sidebar the desktop shows through; only KDE Plasma blurs it. "Turn off window
  transparency" in the command bar (Ctrl+L) makes the window solid.

Problems: start Suvo from a terminal and attach what it prints. Read it first: Suvo's own warnings
hide the addresses of pages, but Chromium's messages can still name a server a page contacted. If
the addresses matter for the problem, start Suvo with `SUVO_LOG_ADDRESSES=1`; the output then
contains addresses you visited.
