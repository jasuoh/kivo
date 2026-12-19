// UNCOMPILED SPIKE (#97). CEF-internal glue between Chromium's extension API
// functions (patched in chrome_browser_extensions_tabs.patch) and the
// client's CefExtensionTabsHandler. Without a handler, IsEnabled() is false
// and every patched function keeps Chromium's own behaviour.

#ifndef CEF_LIBCEF_BROWSER_CHROME_EXTENSIONS_EXTENSION_TABS_H_
#define CEF_LIBCEF_BROWSER_CHROME_EXTENSIONS_EXTENSION_TABS_H_

#include <string>

#include "base/functional/callback.h"
#include "base/types/expected.h"
#include "base/values.h"
#include "chrome/common/extensions/api/tabs.h"
#include "extensions/common/mojom/context_type.mojom.h"
#include "extensions/common/url_pattern_set.h"
#include "url/gurl.h"

class Profile;

namespace extensions {
class Extension;
}

namespace cef::extension_tabs {

inline constexpr char kNoNewWindowsError[] =
    "This browser opens no new windows for extensions.";

// What CreateTab() replies with: a tabs.Tab or a windows.Window value.
enum class Reply { kTab, kWindow };

// True if the client returned a CefExtensionTabsHandler. Also registers the
// client's window with extensions::WindowControllerList on first use.
bool IsEnabled(Profile* profile);

// tabs.query: appends the client's tabs that match |query| (active,
// currentWindow/lastFocusedWindow, windowId, index, url, title; tabs that are
// never pinned, audible, muted, grouped or split) to |result|.
void AppendTabs(Profile* profile,
                bool include_incognito,
                const extensions::Extension* extension,
                extensions::mojom::ContextType context,
                const extensions::api::tabs::Query::Params::QueryInfo& query,
                const extensions::URLPatternSet& url_patterns,
                int window_id,
                int tab_index,
                base::ListValue& result);

// tabs.create / windows.create: asks the client to open |url|. |done| runs
// once with the new tab (or window) value, scrubbed for |extension|, or with
// an error.
void CreateTab(
    Profile* profile,
    const extensions::Extension* extension,
    extensions::mojom::ContextType context,
    Reply reply,
    const GURL& url,
    bool active,
    bool as_popup,
    base::OnceCallback<void(base::expected<base::DictValue, std::string>)>
        done);

// action.openPopup: asks the client to draw the popup of the active tab.
bool OpenPopup(Profile* profile,
               const extensions::Extension& extension,
               int window_id,
               std::string* error);

}  // namespace cef::extension_tabs

#endif  // CEF_LIBCEF_BROWSER_CHROME_EXTENSIONS_EXTENSION_TABS_H_
