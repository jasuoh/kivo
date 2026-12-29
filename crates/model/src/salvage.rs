//! Reading a session file that does not fit the types: from a newer version (an icon or a search
//! engine this one does not know), or damaged. What fits is kept, the rest gets a value that is
//! safe: never a login shared with another space, never an opt-in the user did not give.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::apply::{DEFAULT_COLOR, new_id};
use crate::types::{Bookmark, State, Tab};

/// The state in `text`, as far as it can be read. `None`: it is no JSON object, or holds no space.
pub(crate) fn state(text: &str) -> Option<State> {
    let Ok(Value::Object(mut given)) = serde_json::from_str(text) else {
        return None;
    };
    let spaces: Vec<Value> = items(given.remove("spaces"))
        .into_iter()
        .filter_map(space)
        .collect();
    if spaces.is_empty() {
        return None;
    }
    keep_readable::<crate::SiteDevices>(&mut given, "siteDevices");
    keep_readable::<crate::Extension>(&mut given, "extensions");
    if let Some(Value::Object(shield)) = given.get_mut("shield") {
        keep_readable::<String>(shield, "offSites");
    }
    let mut base = json!({
        "activeSpaceId": "",
        "compact": false,
        "spaces": spaces,
        "shield": { "enabled": true, "blockedOnActiveTab": 0 },
    });
    if has(&given, "sharedStorage") {
        base["sharedStorage"] = new_id().into();
    }
    fill(base, given)
}

fn space(value: Value) -> Option<Value> {
    let Value::Object(mut given) = value else {
        return None;
    };
    for list in ["pinned", "tabs"] {
        let tabs = items(given.remove(list)).into_iter().filter_map(tab);
        given.insert(list.into(), tabs.collect());
    }
    keep_readable::<Bookmark>(&mut given, "bookmarks");
    let mut base = json!({
        "id": new_id(),
        "name": "Space",
        "color": DEFAULT_COLOR,
        "icon": "home",
        "pinned": [],
        "tabs": [],
        "activeTabId": null,
        "split": null,
        // Written only when it is off.
        "history": !given.contains_key("history"),
    });
    if has(&given, "storage") {
        base["storage"] = new_id().into();
    }
    // `Space` leaves out what it does not write itself (the bookmarks of an old session), so the
    // JSON goes on, not the type.
    fitting::<crate::Space>(base, given)
}

fn tab(value: Value) -> Option<Value> {
    let Value::Object(given) = value else {
        return None;
    };
    given.get("url")?.as_str()?;
    let base = json!({
        "id": new_id(),
        "url": "about:blank",
        "title": "",
        "favicon": null,
        "loading": false,
    });
    fitting::<Tab>(base, given)
}

fn has(given: &Map<String, Value>, key: &str) -> bool {
    given.get(key).is_some_and(|v| !v.is_null())
}

fn items(list: Option<Value>) -> Vec<Value> {
    match list {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// Drops the entries of the list at `key` that are no `T`.
fn keep_readable<T: DeserializeOwned>(given: &mut Map<String, Value>, key: &str) {
    if let Some(Value::Array(items)) = given.get_mut(key) {
        items.retain(|item| T::deserialize(item).is_ok());
    }
}

fn fill<T: DeserializeOwned>(base: Value, given: Map<String, Value>) -> Option<T> {
    serde_json::from_value(fitting::<T>(base, given)?).ok()
}

/// `base`, a readable `T`, with each entry of `given` that leaves it readable.
fn fitting<T: DeserializeOwned>(mut base: Value, given: Map<String, Value>) -> Option<Value> {
    for (key, value) in given {
        let entries = base.as_object_mut()?;
        let before = entries.insert(key.clone(), value);
        if T::deserialize(&base).is_err() {
            let entries = base.as_object_mut()?;
            match before {
                Some(before) => entries.insert(key, before),
                None => entries.remove(&key),
            };
        }
    }
    Some(base)
}
