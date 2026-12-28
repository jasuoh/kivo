// Part of the test extension of scripts/check_extensions.py: tells the local server where it runs.
fetch('/ext/content' + location.pathname);
if (location.pathname == '/plain') chrome.runtime.sendMessage(location.origin);
