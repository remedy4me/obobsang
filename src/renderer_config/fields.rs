//! Validate against the same immutable schema for IPC patches and disk reads.
//! An unchanged field may round-trip, but a changed field needs an explicit rule.
use super::{BAD, defaults};
use crate::Result;
use serde_json::{Value, json};
use std::sync::LazyLock;

static STYLES: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("styles.json")).expect("built-in syntax styles")
});
static KEYS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("shortcuts.json")).expect("built-in shortcut map")
});

pub(super) fn apply(namespace: &str, current: &mut Value, patch: &Value) -> Result<()> {
    if !patch.as_object().is_some_and(|o| !o.is_empty()) {
        return Err(BAD);
    }
    match namespace {
        "keymap" => {
            // applyKeymap immediately accesses all six groups after a row edit.
            if current.as_object().is_some_and(|v| v.is_empty()) {
                *current = shortcut_defaults(&KEYS);
            }
            shortcuts(current, patch, &KEYS)
        }
        "editor" | "appearance" | "search" | "fileTree" | "flashcard" | "ocr" | "export"
        | "graph" => merge(namespace, current, patch, &defaults()[namespace]),
        _ => Err(BAD),
    }
}

fn merge(path: &str, current: &mut Value, patch: &Value, base: &Value) -> Result<()> {
    for (name, value) in patch.as_object().ok_or(BAD)? {
        let default = base.get(name).ok_or(BAD)?;
        let slot = current.get_mut(name).ok_or(BAD)?;
        if value.is_null() || value == default {
            *slot = default.clone();
            continue;
        }
        let key = format!("{path}.{name}");
        if default.is_object() {
            merge(&key, slot, value, default)?;
        } else if allowed(&key, value, default) {
            *slot = value.clone();
        } else {
            return Err(BAD);
        }
    }
    Ok(())
}

fn allowed(key: &str, value: &Value, default: &Value) -> bool {
    let Some((parent, name)) = key.rsplit_once('.') else {
        return false;
    };
    if default.is_boolean() && value.is_boolean() {
        return match parent {
            // All these keys are also checked against the embedded schema above.
            "search"
            | "editor.markdown"
            | "appearance.notifications"
            | "appearance.statusBar"
            | "appearance.mobileBars"
            | "export"
            | "graph.local"
            | "graph.global"
            | "graph.local.type"
            | "graph.global.type"
            | "graph.local.d3"
            | "graph.global.d3" => true,
            "editor" => matches!(
                name,
                "fontSizeScrollZoom"
                    | "codeSyntaxHighlightLineNum"
                    | "codeLineWrap"
                    | "codeLigatures"
                    | "displayBookmarkIcon"
                    | "blockGutterMode"
                    | "displayNetImgMark"
                    | "displayImgName"
                    | "displayImgTitleAbove"
                    | "displayImgAlt"
                    | "databaseShowIcon"
                    | "databaseShowRelationIcon"
                    | "databaseAttrShow"
                    | "databaseAttrHideEmpty"
                    | "databaseAttrUseTabs"
                    | "virtualBlockRef"
                    | "checkBlockRef"
                    | "fullWidth"
                    | "readOnly"
                    | "embedBlockBreadcrumb"
                    | "globalBreadcrumb"
                    | "hideBreadcrumbIcons"
                    | "embedBlockBreadcrumbParentPath"
                    | "listLogicalOutdent"
                    | "listItemDotNumberClickFocus"
                    | "keepLoadedContent"
                    | "pageScrollButtons"
                    | "justify"
                    | "rtl"
                    | "autoDirection"
                    | "spellcheck"
                    | "hashTagSearch"
                    | "onlySearchForDoc"
                    | "autoCloseRefBrackets"
                    | "backlinkContainChildren"
                    | "backlinkHideReference"
                    | "backlinkShowBottom"
                    | "headingNumber"
                    | "mathDelimiterCompatibility"
            ),
            "fileTree" => matches!(
                name,
                "alwaysSelectOpenedFile"
                    | "openFilesUseCurrentTab"
                    | "closeTabOnDoubleClick"
                    | "closeWindowOnLastTabClosed"
                    | "restoreDocPosition"
                    | "boxDocEnabled"
                    | "useSVGDefaultIcon"
                    | "allowCreateDeeper"
                    | "closeTabsOnStart"
                    | "createDocAtTop"
                    | "noSplitScreenWhenOpenTab"
            ),
            "appearance" => matches!(
                name,
                "showFloatingDockBar"
                    | "compactMode"
                    | "menuMouseScroll"
                    | "outlineKeepCurrentExpand"
                    | "modeOS"
                    | "hideToolbar"
                    | "hideStatusBar"
                    | "showFloatingStatusBar"
            ),
            "flashcard" => matches!(
                name,
                "showOtherImageMasks"
                    | "mark"
                    | "list"
                    | "blockquote"
                    | "callout"
                    | "superBlock"
                    | "heading"
                    | "deck"
            ),
            "ocr" => matches!(name, "showText" | "showEmpty" | "showError"),
            _ => false,
        };
    }
    let integer = |min, max| value.as_i64().is_some_and(|n| (min..=max).contains(&n));
    let decimal = |min, max| value.as_f64().is_some_and(|n| (min..=max).contains(&n));
    match key {
        "appearance.mode"
        | "fileTree.parentDocTitleClickMode"
        | "editor.headingEmbedMode"
        | "editor.databaseAttrClickMode"
        | "editor.databaseAttrViewMode"
        | "flashcard.openMode" => integer(0, 1),
        "fileTree.docIconClickMode"
        | "editor.databaseAttrLayout"
        | "editor.floatWindowMode"
        | "fileTree.tabStartupMode"
        | "flashcard.reviewMode" => integer(0, 2),
        "fileTree.sort" => integer(0, 15),
        "fileTree.maxListCount" | "fileTree.docTreeBatchSize" => integer(32, 10240),
        "fileTree.maxOpenTabCount" => integer(1, 256),
        "fileTree.recentDocsMaxListCount" => integer(1, 1024),
        "fileTree.recentDocsSort" => matches!(value.as_str(), Some("viewedAt" | "updatedAt")),
        "editor.fontSize" => integer(9, 72),
        "editor.fontWeight" => integer(100, 900),
        "editor.codeTabSpaces" => matches!(value.as_i64(), Some(0 | 2 | 4 | 6 | 8)),
        "editor.cursorSurroundingLines" => integer(0, 20),
        "editor.floatWindowDelay" => integer(0, 2000),
        "editor.dynamicLoadBlocks" => integer(48, 4096),
        "editor.blockRefDynamicAnchorTextMaxLen" => integer(1, 5120),
        "editor.backlinkExpandCount" | "editor.backmentionExpandCount" => integer(-1, 512),
        "editor.backlinkSort"
        | "editor.backmentionSort"
        | "editor.backlinkGlobalSort"
        | "editor.backlinkBlockSort" => integer(0, 8),
        "editor.headingNumberFormat" => matches!(
            value.as_str(),
            Some(
                "decimal-hierarchical"
                    | "upper-alpha-hierarchical"
                    | "lower-alpha-hierarchical"
                    | "upper-roman-hierarchical"
                    | "lower-roman-hierarchical"
                    | "upper-greek-hierarchical"
                    | "lower-greek-hierarchical"
                    | "decimal-parenthesized"
                    | "chinese-document"
            )
        ),
        "appearance.codeBlockThemeLight" | "appearance.codeBlockThemeDark" => value
            .as_str()
            .is_some_and(|s| STYLES.iter().any(|k| k == s)),
        "appearance.pdfTheme.light" | "appearance.pdfTheme.dark" => {
            matches!(value.as_str(), Some("light" | "dark" | "sepia"))
        }
        "search.limit" | "search.backlinkMentionKeywordsLimit" => integer(32, 10240),
        "flashcard.newCardLimit" | "flashcard.reviewCardLimit" => integer(0, 9999),
        "flashcard.requestRetention" => decimal(0.7, 0.99),
        "flashcard.maximumInterval" => integer(1, 36500),
        "graph.global.minRefs" => integer(0, 16384),
        _ if matches!(parent, "graph.local.d3" | "graph.global.d3") => match name {
            "lineOpacity" | "centerStrength" | "collideStrength" => decimal(0., 1.),
            "nodeSize" | "linkWidth" => decimal(0., 100.),
            "collideRadius" | "linkDistance" => decimal(0., 10000.),
            _ => false,
        },
        _ => false,
    }
}

fn shortcut_defaults(schema: &Value) -> Value {
    match schema.as_object() {
        Some(group) => Value::Object(
            group
                .iter()
                .map(|(k, v)| (k.clone(), shortcut_defaults(v)))
                .collect(),
        ),
        None => json!({"default":schema,"custom":schema}),
    }
}

// First launch sends all built-ins from commonHotkey.ts. Later saves contain
// complete rows for changed commands, including optional version-1 bindings.
fn shortcuts(current: &mut Value, patch: &Value, schema: &Value) -> Result<()> {
    for (name, item) in patch.as_object().ok_or(BAD)? {
        let template = schema.get(name).ok_or(BAD)?;
        if template.is_object() {
            let group = current
                .as_object_mut()
                .ok_or(BAD)?
                .entry(name)
                .or_insert_with(|| json!({}));
            shortcuts(group, item, template)?;
            continue;
        }
        if item.is_null() {
            current[name] = json!({"default":template,"custom":template});
            continue;
        }
        let row = item.as_object().ok_or(BAD)?;
        if row
            .keys()
            .any(|k| !matches!(k.as_str(), "default" | "custom" | "bindings"))
            || item["default"] != *template
            || !shortcut(&item["custom"])
        {
            return Err(BAD);
        }
        if let Some(bindings) = row.get("bindings") {
            let keys = bindings["keys"].as_array().ok_or(BAD)?;
            if bindings["version"] != 1
                || keys.len() > 32
                || !keys.iter().all(shortcut)
                || keys.first().map_or("", |v| v.as_str().unwrap_or("")) != item["custom"]
                || bindings
                    .as_object()
                    .ok_or(BAD)?
                    .keys()
                    .any(|k| !matches!(k.as_str(), "version" | "keys" | "priority"))
            {
                return Err(BAD);
            }
            if !bindings["priority"].is_null() {
                let priorities = bindings["priority"].as_object().ok_or(BAD)?;
                for (k, v) in priorities {
                    let (scope, key) = k.rsplit_once(':').unwrap_or(("", k));
                    if scope.len() > 64
                        || !scope
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                        || !keys.iter().any(|val| val == key)
                        || !v
                            .as_i64()
                            .is_some_and(|i| i.unsigned_abs() <= 9_007_199_254_740_991)
                    {
                        return Err(BAD);
                    }
                }
            }
        }
        current[name] = item.clone();
    }
    Ok(())
}

fn shortcut(value: &Value) -> bool {
    let Some(s) = value.as_str() else {
        return false;
    };
    if s.is_empty() {
        return true;
    }
    let key = s.trim_start_matches(['⌘', '⌥', '⌃', '⇧']);
    let modifiers = &s[..s.len() - key.len()];
    if modifiers.chars().count() > 4 {
        return false;
    }
    if matches!(
        key,
        "PageDown"
            | "PageUp"
            | "Home"
            | "End"
            | "Escape"
            | "←"
            | "→"
            | "↑"
            | "↓"
            | "⇥"
            | "⌫"
            | "⌦"
            | "↩"
    ) || key
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
    {
        return true;
    }
    modifiers.contains(['⌘', '⌥', '⌃'])
        && key.len() == 1
        && (key.as_bytes()[0].is_ascii_alphanumeric() || "-=[];',./\\`".contains(key))
}
