// UNCOMPILED SPIKE (#97). See extension_tabs.h. API names follow the Chromium
// 158.0.8127.108 sources; expect small fixes on the first compile.

#include "cef/libcef/browser/chrome/extensions/extension_tabs.h"

#include "cef/include/cef_extension_tabs_handler.h"
#include "cef/libcef/browser/browser_host_base.h"
#include "cef/libcef/browser/context.h"
#include "cef/libcef/browser/request_context_impl.h"
#include "chrome/browser/extensions/extension_action_runner.h"
#include "chrome/browser/extensions/extension_tab_util.h"
#include "chrome/browser/extensions/window_controller.h"
#include "chrome/browser/extensions/window_controller_list.h"
#include "chrome/browser/profiles/profile.h"
#include "components/sessions/content/session_tab_helper.h"
#include "extensions/browser/extension_action.h"
#include "extensions/browser/extension_action_manager.h"
#include "ui/base/base_window.h"

namespace cef::extension_tabs {

namespace {

namespace tabs = extensions::api::tabs;
using extensions::ExtensionTabUtil;

CefRefPtr<CefExtensionTabsHandler> GetHandler() {
  auto app = CefAppManager::Get()->GetApplication();
  if (!app) {
    return nullptr;
  }
  auto bph = app->GetBrowserProcessHandler();
  return bph ? bph->GetExtensionTabsHandler() : nullptr;
}

struct Tabs {
  std::vector<content::WebContents*> contents;
  int active = -1;
};

// The client's tab strip. The window id is written into each tab's
// SessionTabHelper, so ExtensionTabUtil::GetWindowIdOfTab() and
// CreateTabObject() report the client's window for our tabs.
Tabs GetTabs(Profile* profile, SessionID window_id) {
  Tabs out;
  auto handler = GetHandler();
  if (!handler) {
    return out;
  }
  CefExtensionTabsHandler::BrowserList browsers;
  const int active = handler->GetTabs(
      CefRequestContextImpl::GetForBrowserContext(profile), browsers);
  for (size_t i = 0; i < browsers.size(); ++i) {
    auto host = CefBrowserHostBase::FromBrowser(browsers[i]);
    // Only windowless Alloy style browsers of this profile can be tabs.
    if (!host || !host->IsAlloyStyle() || !host->IsWindowless()) {
      continue;
    }
    content::WebContents* contents = host->GetWebContents();
    if (!contents || Profile::FromBrowserContext(
                         contents->GetBrowserContext()) != profile) {
      continue;
    }
    if (auto* helper = sessions::SessionTabHelper::FromWebContents(contents)) {
      helper->SetWindowID(window_id);
    }
    if (static_cast<int>(i) == active) {
      out.active = static_cast<int>(out.contents.size());
    }
    out.contents.push_back(contents);
  }
  return out;
}

// The client's window as ui::BaseWindow. It has no native window: everything
// but focus is a fixed default.
class ClientWindow : public ui::BaseWindow {
 public:
  bool IsActive() const override {
    auto handler = GetHandler();
    return handler && handler->IsWindowFocused();
  }
  bool IsMaximized() const override { return false; }
  bool IsMinimized() const override { return false; }
  bool IsFullscreen() const override { return false; }
  gfx::NativeWindow GetNativeWindow() const override { return {}; }
  gfx::Rect GetRestoredBounds() const override { return {}; }
  ui::mojom::WindowShowState GetRestoredState() const override {
    return ui::mojom::WindowShowState::kNormal;
  }
  gfx::Rect GetBounds() const override { return {}; }
  void Show() override {}
  void Hide() override {}
  bool IsVisible() const override { return true; }
  void ShowInactive() override {}
  void Close() override {}  // Extensions cannot close the client's window.
  void Activate() override {}
  void Deactivate() override {}
  void Maximize() override {}
  void Minimize() override {}
  void Restore() override {}
  void SetBounds(const gfx::Rect&) override {}
  void FlashFrame(bool) override {}
  ui::ZOrderLevel GetZOrderLevel() const override {
    return ui::ZOrderLevel::kNormal;
  }
  void SetZOrderLevel(ui::ZOrderLevel) override {}
};

// One WindowController for the client's window, registered with
// WindowControllerList, so windows.* and "current window" lookups find it.
// GetBrowserWindowInterface() stays nullptr: there is no Browser object.
class ClientWindowController : public extensions::WindowController {
 public:
  explicit ClientWindowController(Profile* profile)
      : WindowController(&window_, profile) {
    extensions::WindowControllerList::GetInstance()->AddExtensionWindow(this);
  }
  ~ClientWindowController() override {
    extensions::WindowControllerList::GetInstance()->RemoveExtensionWindow(
        this);
  }

  SessionID session_id() const { return id_; }

  int GetWindowId() const override { return id_.id(); }
  std::string GetWindowTypeText() const override { return "normal"; }
  void SetFullscreenMode(bool, const GURL&) const override {}
  content::WebContents* GetActiveTab() const override {
    Tabs t = GetTabs(profile(), id_);
    return t.active >= 0 ? t.contents[t.active] : nullptr;
  }
  int GetTabCount() const override {
    return GetTabs(profile(), id_).contents.size();
  }
  content::WebContents* GetWebContentsAt(int i) const override {
    Tabs t = GetTabs(profile(), id_);
    return i >= 0 && i < static_cast<int>(t.contents.size()) ? t.contents[i]
                                                             : nullptr;
  }
  bool IsVisibleToTabsAPIForExtension(const extensions::Extension*,
                                      bool) const override {
    return true;
  }
  base::DictValue CreateWindowValueForExtension(
      const extensions::Extension* extension,
      PopulateTabBehavior populate,
      extensions::mojom::ContextType context) const override {
    base::DictValue dict;
    dict.Set("id", GetWindowId());
    dict.Set("focused", window_.IsActive());
    dict.Set("incognito", profile()->IsOffTheRecord());
    dict.Set("alwaysOnTop", false);
    dict.Set("type", "normal");
    dict.Set("state", "normal");
    if (populate == kPopulateTabs) {
      dict.Set("tabs", CreateTabList(extension, context));
    }
    return dict;
  }
  base::ListValue CreateTabList(
      const extensions::Extension* extension,
      extensions::mojom::ContextType context) const override {
    base::ListValue list;
    Tabs t = GetTabs(profile(), id_);
    for (size_t i = 0; i < t.contents.size(); ++i) {
      list.Append(TabValue(extension, context, t, i).ToValue());
    }
    return list;
  }
  bool OpenOptionsPage(const extensions::Extension* extension,
                       const GURL& url,
                       bool) override {
    auto handler = GetHandler();
    return handler && handler->OnCreateTab(extension->id(), url.spec(), true,
                                           false, nullptr);
  }

  static tabs::Tab TabValue(const extensions::Extension* extension,
                            extensions::mojom::ContextType context,
                            const Tabs& t,
                            size_t i) {
    content::WebContents* contents = t.contents[i];
    tabs::Tab tab = ExtensionTabUtil::CreateTabObject(
        contents,
        ExtensionTabUtil::GetScrubTabBehavior(extension, context, contents),
        extension, /*tab_list=*/nullptr, static_cast<int>(i));
    tab.index = static_cast<int>(i);
    tab.active = static_cast<int>(i) == t.active;
    tab.highlighted = tab.active;
    tab.selected = tab.active;
    return tab;
  }

 private:
  ClientWindow window_;
  const SessionID id_ = SessionID::NewUnique();
};

// One controller per regular profile; incognito shares it (spike scope).
ClientWindowController* ControllerFor(Profile* profile) {
  static base::NoDestructor<
      std::map<Profile*, std::unique_ptr<ClientWindowController>>>
      controllers;
  Profile* original = profile->GetOriginalProfile();
  auto& slot = (*controllers)[original];
  if (!slot) {
    // TODO: erase on ProfileObserver::OnProfileWillBeDestroyed.
    slot = std::make_unique<ClientWindowController>(original);
  }
  return slot.get();
}

}  // namespace

bool IsEnabled(Profile* profile) {
  if (!GetHandler()) {
    return false;
  }
  ControllerFor(profile);
  return true;
}

void AppendTabs(Profile* profile,
                bool include_incognito,
                const extensions::Extension* extension,
                extensions::mojom::ContextType context,
                const tabs::Query::Params::QueryInfo& query,
                const extensions::URLPatternSet& url_patterns,
                int window_id,
                int tab_index,
                base::ListValue& result) {
  if (!IsEnabled(profile)) {
    return;
  }
  ClientWindowController* controller = ControllerFor(profile);
  // currentWindow / lastFocusedWindow / windowId all name the one window;
  // a query for another window id or a non-"normal" type matches nothing.
  if (window_id >= 0 && window_id != controller->GetWindowId()) {
    return;
  }
  if (query.window_type != tabs::WindowType::kNone &&
      query.window_type != tabs::WindowType::kNormal) {
    return;
  }
  // Our tabs are never pinned, audible, muted, discarded, grouped or split.
  if (query.pinned.value_or(false) || query.audible.value_or(false) ||
      query.muted.value_or(false) || query.discarded.value_or(false) ||
      query.group_id.value_or(-1) != -1 ||
      query.split_view_id.value_or(-1) != -1) {
    return;
  }
  Tabs t = GetTabs(profile, controller->session_id());
  for (size_t i = 0; i < t.contents.size(); ++i) {
    content::WebContents* contents = t.contents[i];
    if (!include_incognito && Profile::FromBrowserContext(
                                  contents->GetBrowserContext()) != profile) {
      continue;
    }
    if (tab_index > -1 && static_cast<int>(i) != tab_index) {
      continue;
    }
    const bool active = static_cast<int>(i) == t.active;
    if (query.active && *query.active != active) {
      continue;
    }
    if (query.highlighted && *query.highlighted != active) {
      continue;
    }
    if (!url_patterns.is_empty() &&
        !url_patterns.MatchesURL(contents->GetLastCommittedURL())) {
      continue;
    }
    // Title matching: same as TabsQueryFunction::MatchesTab (left out here).
    result.Append(
        ClientWindowController::TabValue(extension, context, t, i).ToValue());
  }
}

namespace {

class CreateTabCallback : public CefCreateTabCallback {
 public:
  using Done =
      base::OnceCallback<void(base::expected<base::DictValue, std::string>)>;
  CreateTabCallback(Profile* profile,
                    scoped_refptr<const extensions::Extension> extension,
                    extensions::mojom::ContextType context,
                    Reply reply,
                    Done done)
      : profile_(profile),
        extension_(std::move(extension)),
        context_(context),
        reply_(reply),
        done_(std::move(done)) {}

  ~CreateTabCallback() override {
    if (done_) {
      std::move(done_).Run(base::unexpected("The browser refused the tab."));
    }
  }

  void Continue(CefRefPtr<CefBrowser> browser) override {
    // TODO: hop to the UI thread (CEF_POST_TASK) if called elsewhere.
    if (!done_) {
      return;
    }
    ClientWindowController* controller = ControllerFor(profile_);
    Tabs t = GetTabs(profile_, controller->session_id());
    auto host = CefBrowserHostBase::FromBrowser(browser);
    content::WebContents* created = host ? host->GetWebContents() : nullptr;
    auto it = std::find(t.contents.begin(), t.contents.end(), created);
    if (it == t.contents.end()) {
      // Refused, or a popup the client draws: no tab to report.
      std::move(done_).Run(base::unexpected("The browser refused the tab."));
      return;
    }
    if (reply_ == Reply::kWindow) {
      std::move(done_).Run(controller->CreateWindowValueForExtension(
          extension_.get(), extensions::WindowController::kPopulateTabs,
          context_));
      return;
    }
    std::move(done_).Run(
        ClientWindowController::TabValue(extension_.get(), context_, t,
                                         it - t.contents.begin())
            .ToValue());
  }

 private:
  raw_ptr<Profile> profile_;
  scoped_refptr<const extensions::Extension> extension_;
  extensions::mojom::ContextType context_;
  Reply reply_;
  Done done_;
  IMPLEMENT_REFCOUNTING(CreateTabCallback);
};

}  // namespace

void CreateTab(Profile* profile,
               const extensions::Extension* extension,
               extensions::mojom::ContextType context,
               Reply reply,
               const GURL& url,
               bool active,
               bool as_popup,
               CreateTabCallback::Done done) {
  auto handler = GetHandler();
  // Chromium's PrepareURLForNavigation() already refused javascript:, other
  // extensions' pages and chrome:// URLs the extension may not open.
  CefRefPtr<CreateTabCallback> callback = new CreateTabCallback(
      profile, extension, context, reply, std::move(done));
  if (!handler || !handler->OnCreateTab(extension ? extension->id() : "",
                                        url.spec(), active, as_popup,
                                        callback)) {
    callback = nullptr;  // The destructor reports the refusal.
  }
}

bool OpenPopup(Profile* profile,
               const extensions::Extension& extension,
               int window_id,
               std::string* error) {
  ClientWindowController* controller = ControllerFor(profile);
  if (window_id >= 0 && window_id != controller->GetWindowId()) {
    *error = "No window with id: " + base::NumberToString(window_id) + ".";
    return false;
  }
  content::WebContents* tab = controller->GetActiveTab();
  extensions::ExtensionAction* action =
      extensions::ExtensionActionManager::Get(profile)->GetExtensionAction(
          extension);
  const GURL popup =
      action && tab ? action->GetPopupUrl(ExtensionTabUtil::GetTabId(tab))
                    : GURL();
  if (popup.is_empty()) {
    *error = "Extension does not have a popup on the active tab.";
    return false;
  }
  if (!controller->window()->IsActive()) {
    *error = "Cannot show popup for an inactive window.";
    return false;
  }
  // activeTab permission, as when the user clicks the action.
  if (auto* runner = extensions::ExtensionActionRunner::GetForWebContents(tab)) {
    runner->GrantTabPermissions({&extension});
  }
  auto handler = GetHandler();
  if (!handler || !handler->OnOpenPopup(extension.id(), popup.spec())) {
    *error = "The browser refused the popup.";
    return false;
  }
  return true;
}

// Events (CefBrowserHost::NotifyExtensionTabActivated and friends, not shown):
// dispatch tabs.onActivated {tabId, windowId}, tabs.onHighlighted,
// windows.onFocusChanged through extensions::EventRouter::BroadcastEvent, and
// tabs.onCreated / onUpdated / onRemoved from CefBrowserHostBase's existing
// WebContentsObserver hooks for browsers that GetTabs() reports. Bitwarden
// listens to onActivated and onUpdated to refresh its badge and its
// autofill state.

}  // namespace cef::extension_tabs
