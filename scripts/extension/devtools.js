chrome.devtools.panels.create('Check', '', 'panel.html', () =>
  chrome.devtools.inspectedWindow.eval('location.origin', async origin => {
    // The first one is on the test's filter list.
    for (const path of ['/tracker.js?panel', '/ext/panel'])
      await fetch(origin + path).catch(() => {});
  }));
