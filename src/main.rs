#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use obobsang::{
    Draft, Store,
    launch::{Inbox, Launch},
    plugin_runtime::{
        editor::{MenuScope, Selection, Sessions},
        panel::{Panels, Step},
    },
    spaces::{self, Space},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, io::Write, sync::Mutex};
use tauri::{Manager, State, WebviewUrl, WebviewWindowBuilder};

#[cfg(target_os = "linux")]
mod desktop;
mod desktop_spaces;
mod desktop_transfer;
#[cfg(target_os = "linux")]
mod encrypted_editor;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Action {
    SpaceContext,
    ReopenSession {
        begin: bool,
    },
    ActivateSpace,
    SetReopen {
        version: String,
        remember: bool,
        enabled: bool,
        position: Option<spaces::Position>,
    },
    SavePosition {
        lease: String,
        position: Option<spaces::Position>,
    },
    SpaceList,
    OpenSpace {
        id: Option<String>,
        name: Option<String>,
        path: Option<String>,
    },
    Books,
    PdfPage {
        id: i64,
        revision: i64,
        asset: i64,
        page: u32,
        focus: Option<String>,
    },
    PdfImpact {
        id: i64,
        revision: i64,
        asset: i64,
        version: String,
        annotation: String,
    },
    PdfSave {
        id: i64,
        revision: i64,
        asset: i64,
        version: String,
        edit: obobsang::pdf::Edit,
    },
    FullSearch {
        request: Value,
    },
    CancelSearch,
    OcrGet {
        id: i64,
        asset: i64,
    },
    OcrSave {
        id: i64,
        asset: i64,
        version: String,
        text: String,
    },
    RenderMath {
        items: Vec<obobsang::math::Formula>,
    },
    OcrLanguages,
    OcrRecognize {
        id: i64,
        asset: i64,
        language: String,
    },
    LaunchTarget,
    FinishLaunch {
        serial: u64,
    },
    ImportLaunch {
        serial: u64,
        book: i64,
        token: String,
    },
    OpenLink {
        link: String,
    },
    DynamicAnchors {
        id: i64,
        revision: i64,
    },
    PreviewFieldChange {
        id: i64,
        revision: i64,
        request: obobsang::av::FieldChange,
    },
    ApplyFieldChange {
        id: i64,
        revision: i64,
        request: obobsang::av::FieldChange,
        token: [u8; 32],
    },
    PreviewViewChange {
        id: i64,
        revision: i64,
        request: obobsang::av::ViewChange,
    },
    ApplyViewChange {
        id: i64,
        revision: i64,
        request: obobsang::av::ViewChange,
        token: [u8; 32],
    },
    DatabaseSlotCount {
        id: i64,
        revision: i64,
    },
    DatabaseCatalog {
        id: i64,
        revision: i64,
    },
    InsertDatabase {
        id: i64,
        revision: i64,
        index: usize,
        source: obobsang::av::DatabaseSource,
    },
    RenameDatabase {
        id: i64,
        revision: i64,
        name: String,
    },
    DatabaseView {
        id: i64,
        revision: i64,
        block: String,
    },
    SetDatabaseView {
        id: i64,
        revision: i64,
        block: String,
        file: i64,
        file_revision: i64,
        view: String,
    },
    VisualView {
        id: i64,
        view: String,
    },
    ConfigureVisual {
        id: i64,
        revision: i64,
        view: Option<String>,
        name: String,
        config: obobsang::av::VisualConfig,
    },
    AddVisualCard {
        id: i64,
        #[serde(default)]
        versions: std::collections::HashMap<String, String>,
        revision: i64,
        view: String,
        title: String,
        card: obobsang::av::NewCard,
    },
    MoveBoardCard {
        id: i64,
        revision: i64,
        view: String,
        edit: obobsang::av::BoardMove,
    },
    GalleryCover {
        id: i64,
        revision: i64,
        view: String,
        row: String,
    },
    GalleryView {
        id: i64,
        view: String,
    },
    Preview {
        text: String,
    },
    GlobalGraph {
        book: i64,
        #[serde(default)]
        keyword: String,
        workspace: bool,
    },
    RoundPlan {
        book: i64,
        scope: obobsang::cards::RoundScope,
    },
    StartRound {
        book: i64,
        scope: obobsang::cards::RoundScope,
        token: String,
    },
    StudyRound {
        book: i64,
        sid: String,
    },
    #[serde(rename = "round_action")]
    UpdateRound {
        book: i64,
        sid: String,
        token: String,
        action: obobsang::cards::RoundAction,
    },
    StudyCard {
        review: obobsang::cards::StudyRating,
    },
    ReviewCard {
        book: i64,
        card: String,
        revision: String,
        rating: String,
        duration_ms: i64,
    },
    AssetReport {
        book: i64,
    },
    DuplicateAssets {
        book: i64,
    },
    PreviewAssetChange {
        book: i64,
        change: obobsang::assets::AssetChange,
    },
    ApplyAssetChange {
        book: i64,
        change: obobsang::assets::AssetChange,
        key: String,
        token: String,
    },
    ChangeAssets {
        book: i64,
        restore: bool,
        items: Vec<obobsang::assets::AssetSelection>,
    },
    AssetUsage {
        book: i64,
    },
    TableView {
        id: i64,
        view: String,
    },
    RelationCandidates {
        id: i64,
        revision: i64,
        field: String,
        row: String,
        keyword: String,
        page: usize,
    },
    FieldTargets {
        id: i64,
        revision: i64,
        relation: Option<String>,
    },
    PreviewTableFormula {
        id: i64,
        revision: i64,
        view: String,
        edit: obobsang::av::FormulaEdit,
    },
    SetTableFormula {
        id: i64,
        revision: i64,
        view: String,
        edit: obobsang::av::FormulaEdit,
    },
    EditTableFields {
        id: i64,
        revision: i64,
        view: String,
        edit: obobsang::av::FieldEdit,
    },
    SetTableRollup {
        id: i64,
        revision: i64,
        field: String,
        target_revision: i64,
        operator: String,
    },
    SetTableRelation {
        id: i64,
        revision: i64,
        field: String,
        row: String,
        target_revision: i64,
        items: Vec<String>,
    },
    EditTableOption {
        id: i64,
        revision: i64,
        field: String,
        edit: obobsang::av::OptionEdit,
    },
    PreviewTableFilters {
        id: i64,
        revision: i64,
        view: String,
        #[serde(default)]
        versions: std::collections::HashMap<String, String>,
        filters: Value,
    },
    SetTableFilters {
        id: i64,
        revision: i64,
        view: String,
        #[serde(default)]
        versions: std::collections::HashMap<String, String>,
        filters: Value,
    },
    SetTableGroup {
        id: i64,
        revision: i64,
        view: String,
        // Require an explicit null to remove a grouping.
        field: Value,
        hide_empty: bool,
    },
    FoldTableGroup {
        id: i64,
        revision: i64,
        view: String,
        group: String,
        folded: bool,
    },
    AddTableView {
        id: i64,
        revision: i64,
        name: String,
    },
    RenameTableView {
        id: i64,
        revision: i64,
        view: String,
        name: String,
    },
    Plugins,
    InspectTheme {
        path: std::path::PathBuf,
    },
    ThemeColors {
        css: String,
    },
    InspectPluginPackage {
        path: std::path::PathBuf,
    },
    ApplyPluginPackage {
        path: std::path::PathBuf,
        name: String,
        digest: String,
        token: Option<String>,
    },
    RollbackPlugin {
        name: String,
        token: String,
    },
    InstallPlugin {
        path: std::path::PathBuf,
    },
    ClearPluginData {
        name: String,
        token: String,
    },
    RemovePlugin {
        name: String,
        token: String,
    },
    SetPlugin {
        name: String,
        token: String,
        enabled: bool,
    },
    OpenEditorMenu {
        name: String,
        token: String,
        selection: Selection,
        scope: MenuScope,
    },
    PreviewEditorMenu {
        receipt: String,
        index: usize,
    },
    PreviewEditorCommand {
        name: String,
        token: String,
        command: String,
        selection: Selection,
    },
    ApplyEditorCommand {
        id: i64,
        receipt: String,
    },
    CancelEditorCommand {
        receipt: String,
    },
    PluginPanel {
        name: String,
        token: String,
        steps: Vec<Step>,
    },
    ApplyPluginPanel {
        receipt: String,
    },
    CancelPluginPanel {
        receipt: String,
    },
    PluginSettings {
        name: String,
        token: String,
        submission: Option<obobsang::plugin_runtime::settings::Submission>,
    },
    RunPlugin {
        name: String,
        token: String,
        command: Option<String>,
    },
    Cards {
        book: i64,
    },
    PrepareCardSource {
        id: i64,
        revision: i64,
        book: i64,
    },
    CardBlocks {
        book: i64,
        note: i64,
    },
    SaveQa {
        edit: obobsang::cards::QaEdit,
    },
    ManageCard {
        book: i64,
        target: obobsang::cards::Target,
        change: obobsang::cards::Management,
    },
    CreateCard {
        id: i64,
        revision: i64,
        block: String,
    },
    PreviewLocalSync {
        book: i64,
        path: std::path::PathBuf,
    },
    LocalSyncCompare {
        book: i64,
        path: std::path::PathBuf,
        token: String,
        document: String,
    },
    ApplySyncSelection {
        book: i64,
        path: std::path::PathBuf,
        token: String,
        choices: Vec<obobsang::local_sync::Choice>,
    },
    ApplyLocalSync {
        book: i64,
        path: std::path::PathBuf,
        token: String,
    },
    #[cfg(target_os = "linux")]
    CheckUpdates {
        request: Box<desktop_transfer::Update>,
    },
    #[cfg(target_os = "linux")]
    AutoBackup {
        request: Box<desktop_transfer::Automatic>,
    },
    Transfer {
        request: Box<desktop_transfer::Request>,
    },
    RepoList {
        path: std::path::PathBuf,
        secret: String,
    },
    RepoCreate {
        previous: Option<std::path::PathBuf>,
        book: i64,
        secret: String,
    },
    RepoRestore {
        id: Option<String>,
        path: std::path::PathBuf,
        secret: String,
    },
    ImportText {
        book: i64,
        files: Vec<obobsang::md_import::TextFile>,
    },
    Search {
        book: Option<i64>,
        query: String,
        kind: String,
        tag: String,
        cursor: Option<obobsang::search::Cursor>,
    },
    TitleParts {
        id: i64,
        revision: i64,
    },
    EditTitle {
        id: i64,
        revision: i64,
        edits: Vec<obobsang::title_edit::TitleEdit>,
    },
    Attributes {
        id: i64,
        revision: i64,
    },
    SaveAttributes {
        id: i64,
        revision: i64,
        changes: Vec<obobsang::attributes::AttributePatch>,
    },
    Backup,
    Templates {
        book: i64,
    },
    RenderTemplate {
        note: Option<i64>,
        book: i64,
        resource: i64,
    },
    Graph {
        id: i64,
    },
    PreviewRowChange {
        id: i64,
        revision: i64,
        request: obobsang::av::RowChange,
    },
    ApplyRowChange {
        id: i64,
        revision: i64,
        request: obobsang::av::RowChange,
        token: [u8; 32],
    },
    AddTableRow {
        id: i64,
        view: String,
        #[serde(default)]
        versions: std::collections::HashMap<String, String>,
        revision: i64,
        title: String,
    },
    Daily {
        book: i64,
        date: String,
    },
    TagOrder {
        book: Option<i64>,
    },
    ReorderTag {
        book: Option<i64>,
        label: String,
        target: String,
        position: String,
        token: String,
    },
    PreviewTags {
        book: Option<i64>,
        change: obobsang::tags::TagChange,
    },
    ApplyTags {
        book: Option<i64>,
        change: obobsang::tags::TagChange,
        token: String,
    },
    UndoTags {
        token: String,
    },
    Markers {
        book: Option<i64>,
        tags: bool,
    },
    Download {
        id: i64,
    },
    Assets {
        id: i64,
    },
    Resolve {
        id: i64,
        target: String,
    },
    Table {
        id: i64,
    },
    SaveTable {
        id: i64,
        view: String,
        #[serde(default)]
        versions: std::collections::HashMap<String, String>,
        revision: i64,
        edits: Vec<obobsang::av::CellEdit>,
    },
    ReaderDocument {
        id: i64,
        revision: i64,
    },
    Document {
        id: i64,
        revision: i64,
    },
    ParseClip {
        format: String,
        data: String,
    },
    EditLive {
        id: i64,
        revision: i64,
        edits: Vec<obobsang::blocks::Edit>,
        lines: Vec<obobsang::live::Line>,
    },
    Edit {
        id: i64,
        revision: i64,
        edits: Vec<obobsang::blocks::Edit>,
    },
    ExportSy {
        id: i64,
        revision: i64,
    },
    Workspace {
        path: std::path::PathBuf,
    },
    ImportPackage {
        path: std::path::PathBuf,
    },
    ExportPackage {
        book: i64,
        selection: Option<(i64, i64)>,
    },
    Snapshot {
        book: i64,
        current: bool,
    },
    Resources {
        book: i64,
    },
    Tree {
        book: i64,
    },
    Move {
        id: i64,
        revision: i64,
        parent: Option<i64>,
        book: i64,
    },
    References {
        id: i64,
        revision: i64,
    },
    Links {
        id: i64,
    },
    BookCatalog,
    ChangeBook {
        book: i64,
        stamp: String,
        change: obobsang::book_state::Change,
    },
    EnsureNotebookDocument {
        book: i64,
    },
    AddWorkspaceBook {
        workspace: i64,
        name: String,
    },
    RenameBook {
        book: i64,
        expected: String,
        name: String,
    },
    AddBook {
        name: String,
    },
    List {
        book: Option<i64>,
        trash: bool,
        query: String,
        offset: u32,
    },
    TabHeads {
        ids: Vec<i64>,
    },
    PreviewDuplicate {
        id: i64,
        revision: i64,
        tree: bool,
    },
    Duplicate {
        id: i64,
        revision: i64,
        tree: bool,
        token: String,
    },
    Get {
        id: i64,
    },
    Create {
        book: i64,
        draft: Draft,
    },
    Save {
        id: i64,
        revision: i64,
        draft: Draft,
    },
    Trash {
        id: i64,
        revision: i64,
        trash: bool,
    },
    Import {
        book: i64,
        files: Vec<String>,
    },
    ImportNativeHistory {
        book: i64,
        path: std::path::PathBuf,
        from: String,
        to: String,
    },
    NativeHistory {
        book: i64,
        query: obobsang::native_history::Query,
    },
    CompareNativeHistory {
        book: i64,
        entry: i64,
    },
    RestoreNativeHistory {
        book: i64,
        entry: i64,
        token: String,
    },
    History {
        id: i64,
    },
    Restore {
        id: i64,
        revision: i64,
        version: i64,
    },
    MediaInfo {
        id: i64,
        revision: i64,
        path: Vec<usize>,
    },
    MediaMark {
        id: i64,
        revision: i64,
        path: Vec<usize>,
        token: String,
        ms: u64,
        caption: String,
    },
    #[cfg(target_os = "linux")]
    PreviewMdFolder {
        path: std::path::PathBuf,
        to: obobsang::md_tree::Destination,
    },
    #[cfg(target_os = "linux")]
    ImportMdFolder {
        path: std::path::PathBuf,
        to: obobsang::md_tree::Destination,
        choice: obobsang::md_tree::Selection,
    },
    #[cfg(target_os = "linux")]
    PreviewMdExport {
        id: i64,
        revision: i64,
        tree: bool,
    },
    #[cfg(target_os = "linux")]
    ExportMdTree {
        id: i64,
        revision: i64,
        tree: bool,
        choice: obobsang::md_tree::Selection,
    },
    PreviewHtml {
        id: i64,
        revision: i64,
        tree: bool,
    },
    ExportHtml {
        id: i64,
        revision: i64,
        options: obobsang::web_export::Options,
    },
    Export {
        id: i64,
        original: bool,
    },
}

fn run(
    state: &Mutex<Store>,
    window: &str,
    action: Action,
    app: &tauri::AppHandle,
) -> Result<Value, Box<dyn std::error::Error>> {
    // Only exporting the SQLite snapshot needs exclusive access. Compression
    // and key derivation should not block edits in other windows.
    let lock = || {
        state
            .lock()
            .map_err(|_| obobsang::Error::Invalid("数据库已锁定"))
    };
    let action = match action {
        Action::ImportNativeHistory {
            book,
            path,
            from,
            to,
        } => {
            let source = lock()?.history_source(book)?;
            // Never block the database mutex on filesystem traversal or parsing.
            let batch = source.read(&path, &from, &to)?;
            return Ok(json!(lock()?.import_native_history(batch)?));
        }
        Action::SpaceList => return Ok(json!(app.state::<Space>().catalog()?)),
        Action::OpenSpace { id, name, path } => {
            desktop_spaces::launch(&app.state::<Space>(), id, name, path)?;
            return Ok(Value::Null);
        }
        Action::RenderMath { items } => return Ok(json!(obobsang::math::render(items)?)),
        Action::PdfPage {
            id,
            revision,
            asset,
            page,
            focus,
        } => {
            let pdf = lock()?.pdf_input(id, revision, asset)?;
            return Ok(json!(pdf.render(page, focus.as_deref())?));
        }
        Action::PdfImpact {
            id,
            revision,
            asset,
            version,
            annotation,
        } => {
            return Ok(json!(lock()?.pdf_impact(
                id,
                revision,
                asset,
                &version,
                &annotation
            )?));
        }
        Action::PdfSave {
            id,
            revision,
            asset,
            version,
            edit,
        } => {
            let pdf = lock()?.pdf_input(id, revision, asset)?;
            let change = pdf.prepare(&version, edit)?;
            return Ok(json!(lock()?.pdf_commit(change)?));
        }
        Action::OcrLanguages => return Ok(json!(obobsang::ocr_engine::languages()?)),
        Action::OcrRecognize {
            id,
            asset,
            language,
        } => {
            // Never hold the SQLite handle during model loading or OCR.
            let image = lock()?.ocr_image(id, asset)?;
            return Ok(json!(obobsang::ocr_engine::recognize(&image, &language)?));
        }
        Action::Preview { text } => return Ok(obobsang::preview::parse(&text)?),
        Action::OpenEditorMenu {
            name,
            token,
            selection,
            scope,
        } => {
            let work = lock()?.prepare_editor_menu(&name, &token, selection, scope)?;
            let pending = work.run()?;
            return Ok(json!(app.state::<Sessions>().preview(
                &*lock()?,
                window,
                pending
            )?));
        }
        Action::PreviewEditorMenu { receipt, index } => {
            let work =
                app.state::<Sessions>()
                    .prepare_menu_click(&*lock()?, window, &receipt, index)?;
            let pending = work.run()?;
            return Ok(json!(app.state::<Sessions>().preview(
                &*lock()?,
                window,
                pending
            )?));
        }
        Action::PreviewEditorCommand {
            name,
            token,
            command,
            selection,
        } => {
            let work = lock()?.prepare_editor_command(&name, &token, command, selection)?;
            // Never hold the database mutex while QuickJS is running.
            let pending = work.run()?;
            return Ok(json!(app.state::<Sessions>().preview(
                &*lock()?,
                window,
                pending
            )?));
        }
        Action::ApplyEditorCommand { id, receipt } => {
            return Ok(json!(app.state::<Sessions>().apply(
                &*lock()?,
                window,
                id,
                &receipt
            )?));
        }
        Action::CancelEditorCommand { receipt } => {
            app.state::<Sessions>().cancel(window, &receipt);
            return Ok(Value::Null);
        }
        Action::InspectTheme { path } => {
            return Ok(json!(obobsang::plugins::themes::inspect(&path)?));
        }
        Action::ThemeColors { css } => return Ok(json!(obobsang::plugins::themes::css(&css)?)),
        Action::InspectPluginPackage { path } => {
            let package = obobsang::plugins::Package::open(&path)?;
            return Ok(json!(lock()?.inspect_plugin_package(package)?));
        }
        Action::ApplyPluginPackage {
            path,
            name,
            digest,
            token,
        } => {
            let package = obobsang::plugins::Package::open(&path)?;
            return Ok(json!(lock()?.apply_plugin_package(
                package,
                &name,
                &digest,
                token.as_deref()
            )?));
        }
        Action::PluginPanel { name, token, steps } => {
            let request = lock()?.prepare_plugin_panel(&name, &token, &steps)?;
            let output = request.run()?;
            return Ok(json!(app.state::<Panels>().preview(
                &*lock()?,
                window,
                output
            )?));
        }
        Action::ApplyPluginPanel { receipt } => {
            return Ok(json!(app.state::<Panels>().apply(
                &*lock()?,
                window,
                &receipt
            )?));
        }
        Action::CancelPluginPanel { receipt } => {
            app.state::<Panels>().cancel(window, &receipt);
            return Ok(Value::Null);
        }
        Action::PluginSettings {
            name,
            token,
            submission,
        } => {
            let request = lock()?.prepare_plugin_settings(&name, &token, submission)?;
            let result = request.run()?;
            return Ok(json!(lock()?.finish_plugin(result)?));
        }
        Action::RunPlugin {
            name,
            token,
            command,
        } => {
            let request = lock()?.prepare_plugin_at(&name, command, &token)?;
            // Never run JS while holding the database lock.
            let result = request.run()?;
            return Ok(json!(lock()?.finish_plugin(result)?));
        }
        #[cfg(target_os = "linux")]
        Action::CheckUpdates { request } => {
            if window != "main" {
                return Err("请在主窗口检查远端更新".into());
            }
            return Ok(request.execute(
                &app.state::<obobsang::repository::automatic::Service>(),
                state,
                || {
                    let windows = app.webview_windows();
                    windows.len() == 1 && windows.contains_key("main")
                },
            )?);
        }
        #[cfg(target_os = "linux")]
        Action::AutoBackup { request } => {
            if window != "main" {
                return Err("请在主窗口设置自动备份".into());
            }
            return Ok(request.execute(&app.state::<obobsang::repository::automatic::Service>())?);
        }
        Action::Transfer { request } => {
            return Ok(desktop_transfer::execute(*request, &profile(app))?);
        }
        Action::RepoList { path, secret } => {
            let secret = zeroize::Zeroizing::new(secret);
            if !path.is_absolute() {
                return Err("需要可信仓库的绝对路径".into());
            }
            return Ok(json!(obobsang::repository::list(&path, &secret)?));
        }
        Action::RepoCreate {
            book,
            secret,
            previous,
        } => {
            let secret = zeroize::Zeroizing::new(secret);
            let dir = profile(app).join("repositories");
            fs::create_dir_all(&dir)?;
            let output = dir.join(uuid::Uuid::new_v4().to_string());
            let staging = obobsang::repository::private_dir(&dir)?;
            let data = staging.path().join("data");
            lock()?.export_current(book, &data)?;
            let snap = if let Some(path) = previous {
                if !path.is_absolute() {
                    return Err("需要可信仓库的绝对路径".into());
                }
                obobsang::repository::create_from(&data, &output, &secret, &path)?
            } else {
                obobsang::repository::create(&data, &output, &secret)?
            };
            return Ok(json!(snap));
        }
        Action::RepoRestore { path, secret, id } => {
            let secret = zeroize::Zeroizing::new(secret);
            if !path.is_absolute() {
                return Err("需要可信仓库的绝对路径".into());
            }
            let dir = profile(app).join("restored");
            fs::create_dir_all(&dir)?;
            let output = dir.join(uuid::Uuid::new_v4().to_string());
            let snap = if let Some(id) = id {
                obobsang::repository::restore_at(&path, &output, &secret, &id)?
            } else {
                obobsang::repository::restore(&path, &output, &secret)?
            };
            return Ok(json!(snap));
        }
        other => other,
    };
    let mut store = lock()?;
    Ok(match action {
        Action::ReopenSession { .. }
        | Action::ActivateSpace
        | Action::SetReopen { .. }
        | Action::SavePosition { .. }
            if window != "main" =>
        {
            return Err("只能通过主窗口管理恢复设置".into());
        }
        Action::ReopenSession { begin } => {
            let pending = app.state::<Inbox>().has_pending();
            let session = app.state::<Space>().session(&store, begin, pending)?;
            json!({"session": session, "pending": pending})
        }
        Action::ActivateSpace => {
            app.state::<Space>().activate(&store)?;
            Value::Null
        }
        Action::SetReopen {
            version,
            remember,
            enabled,
            position,
        } => json!(
            app.state::<Space>()
                .configure(&store, &version, remember, enabled, position)?
        ),
        Action::SavePosition { lease, position } => {
            app.state::<Space>()
                .save_position(&store, &lease, position)?;
            Value::Null
        }
        Action::SpaceContext => json!(app.state::<Space>().context(&store)?),
        Action::OpenSpace { .. } | Action::SpaceList => unreachable!(),
        Action::PreviewLocalSync { book, path } => json!(store.preview_local_sync(book, &path)?),
        Action::LocalSyncCompare {
            book,
            path,
            token,
            document,
        } => json!(store.local_sync_compare(book, &path, &token, &document)?),
        Action::ApplySyncSelection {
            book,
            path,
            token,
            choices,
        } => json!(store.apply_sync_selection(book, &path, &token, choices)?),
        Action::ApplyLocalSync { book, path, token } => {
            json!(store.apply_local_sync(book, &path, &token)?)
        }
        Action::OpenLink { link } => json!(store.launch_target(&link)?),
        Action::LaunchTarget => app.state::<Inbox>().target(&store),
        Action::FinishLaunch { serial } => {
            app.state::<Inbox>().finish(serial)?;
            Value::Null
        }
        Action::ImportLaunch {
            serial,
            book,
            token,
        } => {
            json!(
                app.state::<Inbox>()
                    .import(&mut store, serial, book, &token)?
            )
        }
        Action::GlobalGraph {
            book,
            workspace,
            keyword,
        } => json!(store.global_graph_filter(book, workspace, &keyword)?),
        Action::AssetReport { book } => json!(store.asset_report(book)?),
        Action::DuplicateAssets { book } => json!(store.duplicate_assets(book)?),
        Action::PreviewAssetChange { book, change } => {
            json!(store.preview_asset_change(book, &change)?)
        }
        Action::ApplyAssetChange {
            book,
            change,
            key,
            token,
        } => {
            store.apply_asset_change(book, &change, &key, &token)?;
            Value::Null
        }
        Action::ChangeAssets {
            book,
            restore,
            items,
        } => {
            store.change_assets(book, restore, &items)?;
            Value::Null
        }
        Action::AssetUsage { book } => json!(store.asset_usage(book)?),
        Action::RoundPlan { book, scope } => json!(store.round_plan(book, &scope)?),
        Action::StartRound { book, scope, token } => {
            json!(store.start_round(book, &scope, &token)?)
        }
        Action::StudyRound { book, sid } => json!(store.study_round(book, &sid)?),
        Action::UpdateRound {
            book,
            sid,
            token,
            action,
        } => {
            store.round_action(book, &sid, &token, action)?;
            Value::Null
        }
        Action::StudyCard { review } => json!(store.study_card(review)?),
        Action::ReviewCard {
            book,
            card,
            revision,
            rating,
            duration_ms,
        } => json!(store.review_card(book, &card, &revision, &rating, duration_ms)?),
        Action::TableView { id, view } => json!(store.table_view(id, &view)?),
        Action::RelationCandidates {
            id,
            revision,
            field,
            row,
            keyword,
            page,
        } => {
            json!(store.relation_candidates(id, revision, &field, &row, &keyword, page)?)
        }
        Action::FieldTargets {
            id,
            revision,
            relation,
        } => json!(store.field_targets(id, revision, relation.as_deref())?),
        Action::PreviewTableFormula {
            id,
            revision,
            view,
            edit,
        } => json!(store.preview_table_formula(id, revision, &view, edit)?),
        Action::SetTableFormula {
            id,
            revision,
            view,
            edit,
        } => json!(store.set_table_formula(id, revision, &view, edit)?),
        Action::EditTableFields {
            id,
            revision,
            view,
            edit,
        } => json!(store.edit_table_fields(id, revision, &view, edit)?),
        Action::SetTableRollup {
            id,
            revision,
            field,
            target_revision,
            operator,
        } => {
            store.set_table_rollup(id, revision, &field, target_revision, &operator)?;
            Value::Null
        }
        Action::SetTableRelation {
            id,
            revision,
            field,
            row,
            target_revision,
            items,
        } => {
            store.set_table_relation(id, revision, &field, &row, target_revision, items)?;
            Value::Null
        }
        Action::EditTableOption {
            id,
            revision,
            field,
            edit,
        } => {
            store.edit_table_option(id, revision, &field, edit)?;
            Value::Null
        }
        Action::PreviewTableFilters {
            id,
            revision,
            view,
            versions,
            filters,
        } => {
            json!(store.check_filters(id, revision, &view, filters, &versions, false)?)
        }
        Action::SetTableFilters {
            id,
            revision,
            view,
            versions,
            filters,
        } => {
            store.check_filters(id, revision, &view, filters, &versions, true)?;
            Value::Null
        }
        Action::SetTableGroup {
            id,
            revision,
            view,
            field,
            hide_empty,
        } => {
            let field = match &field {
                Value::Null => None,
                Value::String(name) => Some(name.as_str()),
                _ => return Err(obobsang::Error::Invalid("分组字段无效").into()),
            };
            store.set_table_group(id, revision, &view, field, hide_empty)?;
            Value::Null
        }
        Action::FoldTableGroup {
            id,
            revision,
            view,
            group,
            folded,
        } => {
            store.fold_table_group(id, revision, &view, &group, folded)?;
            Value::Null
        }
        Action::AddTableView { id, revision, name } => {
            json!(store.add_table_view(id, revision, &name)?)
        }
        Action::RenameTableView {
            id,
            revision,
            view,
            name,
        } => {
            store.rename_table_view(id, revision, &view, &name)?;
            Value::Null
        }
        Action::Plugins => json!(store.plugins()?),
        Action::RollbackPlugin { name, token } => json!(store.rollback_plugin_at(&name, &token)?),
        Action::InstallPlugin { path } => json!(store.install_plugin(&path)?),
        Action::ClearPluginData { name, token } => json!(store.clear_plugin_data(&name, &token)?),
        Action::RemovePlugin { name, token } => json!(store.remove_plugin_at(&name, &token)?),
        Action::SetPlugin {
            name,
            token,
            enabled,
        } => json!(store.set_plugin_at(&name, enabled, &token)?),
        Action::OcrGet { id, asset } => json!(store.ocr_get(id, asset)?),
        Action::OcrSave {
            id,
            asset,
            version,
            text,
        } => {
            store.ocr_save(id, asset, &version, &text)?;
            Value::Null
        }
        #[cfg(target_os = "linux")]
        Action::CheckUpdates { .. } | Action::AutoBackup { .. } => unreachable!(),
        Action::ImportNativeHistory { .. }
        | Action::PdfPage { .. }
        | Action::PdfImpact { .. }
        | Action::PdfSave { .. }
        | Action::FullSearch { .. }
        | Action::CancelSearch
        | Action::OcrRecognize { .. }
        | Action::RenderMath { .. }
        | Action::OcrLanguages
        | Action::Preview { .. }
        | Action::OpenEditorMenu { .. }
        | Action::PreviewEditorMenu { .. }
        | Action::PreviewEditorCommand { .. }
        | Action::ApplyEditorCommand { .. }
        | Action::CancelEditorCommand { .. }
        | Action::InspectTheme { .. }
        | Action::ThemeColors { .. }
        | Action::InspectPluginPackage { .. }
        | Action::ApplyPluginPackage { .. }
        | Action::PluginPanel { .. }
        | Action::ApplyPluginPanel { .. }
        | Action::CancelPluginPanel { .. }
        | Action::PluginSettings { .. }
        | Action::RunPlugin { .. }
        | Action::Transfer { .. }
        | Action::RepoList { .. }
        | Action::RepoCreate { .. }
        | Action::RepoRestore { .. } => {
            unreachable!()
        }
        Action::ImportText { book, files } => json!(store.import_text(book, files)?),
        Action::Search {
            book,
            query,
            kind,
            tag,
            cursor,
        } => json!(store.search(book, &query, &kind, &tag, cursor)?),
        Action::TitleParts { id, revision } => json!(store.title_parts(id, revision)?),
        Action::EditTitle {
            id,
            revision,
            edits,
        } => json!(store.edit_title(id, revision, edits)?),
        Action::Attributes { id, revision } => json!(store.attributes(id, revision)?),
        Action::SaveAttributes {
            id,
            revision,
            changes,
        } => json!(store.save_attributes(id, revision, changes)?),
        Action::Cards { book } => json!(store.cards(book)?),
        Action::PrepareCardSource { id, revision, book } => {
            json!(store.prepare_card_source(id, revision, book)?)
        }
        Action::CardBlocks { book, note } => json!(store.card_blocks(book, note)?),
        Action::SaveQa { edit } => json!(store.save_qa(edit)?),
        Action::ManageCard {
            book,
            target,
            change,
        } => json!(store.manage_card(book, target, change)?),
        Action::CreateCard {
            id,
            revision,
            block,
        } => json!(store.create_card(id, revision, &block)?),
        Action::Templates { book } => json!(store.templates(book)?),
        Action::RenderTemplate {
            book,
            resource,
            note,
        } => json!(store.render_template_for(book, resource, note)?),
        Action::DynamicAnchors { id, revision } => json!(store.dynamic_anchors(id, revision)?),
        Action::PreviewFieldChange {
            id,
            revision,
            request,
        } => json!(store.preview_field_change(id, revision, request)?),
        Action::ApplyFieldChange {
            id,
            revision,
            request,
            token,
        } => json!(store.apply_field_change(id, revision, request, token)?),
        Action::PreviewViewChange {
            id,
            revision,
            request,
        } => json!(store.preview_view_change(id, revision, request)?),
        Action::ApplyViewChange {
            id,
            revision,
            request,
            token,
        } => json!(store.apply_view_change(id, revision, request, token)?),
        Action::DatabaseSlotCount { id, revision } => {
            json!(store.database_slot_count(id, revision)?)
        }
        Action::DatabaseCatalog { id, revision } => json!(store.database_catalog(id, revision)?),
        Action::InsertDatabase {
            id,
            revision,
            index,
            source,
        } => json!(store.insert_database(id, revision, index, source)?),
        Action::RenameDatabase { id, revision, name } => {
            json!(store.rename_database(id, revision, &name)?)
        }
        Action::DatabaseView {
            id,
            revision,
            block,
        } => json!(store.database_view(id, revision, &block)?),
        Action::SetDatabaseView {
            id,
            revision,
            block,
            file,
            file_revision,
            view,
        } => json!(store.set_database_view(id, revision, &block, file, file_revision, &view)?),
        Action::VisualView { id, view } => json!(store.visual_view(id, &view)?),
        Action::ConfigureVisual {
            id,
            revision,
            view,
            name,
            config,
        } => json!(store.configure_visual(id, revision, view.as_deref(), &name, config)?),
        Action::AddVisualCard {
            id,
            versions,
            revision,
            view,
            title,
            card,
        } => json!(store.append_view_row(id, revision, &view, &title, Some(card), &versions)?),
        Action::MoveBoardCard {
            id,
            revision,
            view,
            edit,
        } => {
            store.move_board_card(id, revision, &view, edit)?;
            Value::Null
        }
        Action::GalleryCover {
            id,
            revision,
            view,
            row,
        } => json!(store.gallery_cover(id, revision, &view, &row)?),
        Action::GalleryView { id, view } => json!(store.gallery_view(id, &view)?),
        Action::Graph { id } => json!(store.graph(id)?),
        Action::PreviewRowChange {
            id,
            revision,
            request,
        } => json!(store.preview_row_change(id, revision, request)?),
        Action::ApplyRowChange {
            id,
            revision,
            request,
            token,
        } => json!(store.apply_row_change(id, revision, request, token)?),
        Action::AddTableRow {
            id,
            view,
            versions,
            revision,
            title,
        } => json!(if view.is_empty() {
            store.add_table_row(id, revision, &title)?
        } else {
            store.append_view_row(id, revision, &view, &title, None, &versions)?
        }),
        Action::Backup => {
            let dir = profile(app).join("backups");
            fs::create_dir_all(&dir)?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            let target = dir.join(format!("obobsang-{stamp}.sqlite"));
            store.backup(&target)?;
            json!(target)
        }
        Action::References { id, revision } => json!(store.references(id, revision)?),
        Action::Links { id } => json!(store.links(id)?),
        Action::Workspace { path } => json!(store.import_workspace(&path)?),
        Action::ImportPackage { path } => json!(store.import_sy_package(&path)?),
        Action::ExportPackage { book, selection } => {
            #[cfg(not(feature = "smoke"))]
            let dir = app.path().download_dir()?.join("obobsang");
            #[cfg(feature = "smoke")]
            let dir = profile(app).join("packages");
            fs::create_dir_all(&dir)?;
            let kind = if selection.is_some() { "tree" } else { "book" };
            let target = dir.join(format!("{kind}-{}.sy.zip", uuid::Uuid::new_v4()));
            store.export_sy_package(book, selection, &target)?;
            json!(target)
        }
        Action::Snapshot { book, current } => {
            let dir = app.path().download_dir()?.join("obobsang");
            fs::create_dir_all(&dir)?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            let prefix = if current { "current" } else { "source" };
            let target = dir.join(format!("{prefix}-{stamp}"));
            if current {
                store.export_current(book, &target)?
            } else {
                store.export_snapshot(book, &target)?;
            }
            json!(target)
        }
        Action::Tree { book } => json!(store.tree(book)?),
        Action::Resources { book } => json!(store.resources(book)?),
        Action::Move {
            id,
            revision,
            parent,
            book,
        } => {
            store.move_note(id, revision, parent, book)?;
            Value::Null
        }
        Action::Document { id, revision } => store.display_document(id, revision)?,
        Action::ReaderDocument { id, revision } => {
            // Derive numbering from this exact revision, including in trash.
            // An invalid heading level must not prevent reading the body.
            let doc = store.display_document(id, revision)?;
            let numbers = obobsang::api::heading_numbers(&doc).unwrap_or_else(|_| json!({}));
            let mut view = json!({});
            view["databases"] = store.database_labels(id, &doc);
            view["doc"] = doc;
            view["numbers"] = numbers;
            view
        }
        Action::ParseClip { format, data } => json!(store.parse_clipboard(&format, &data)?),
        Action::EditLive {
            id,
            revision,
            edits,
            lines,
        } => json!(store.edit_live(id, revision, edits, lines)?),
        Action::Edit {
            id,
            revision,
            edits,
        } => json!(store.edit(id, revision, edits)?),
        Action::ExportSy { id, revision } => {
            let (key, bytes) = store.sy_bytes(id, revision)?;
            let dir = app.path().download_dir()?.join("obobsang");
            fs::create_dir_all(&dir)?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            let target = dir.join(format!("edited-{stamp}"));
            fs::create_dir(&target)?;
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
                return Err("无效文档名".into());
            }
            let path = target.join(format!("{key}.sy"));
            let mut out = fs::File::create_new(&path)?;
            out.write_all(&bytes)?;
            out.sync_all()?;
            json!(path)
        }
        Action::Table { id } => json!(store.table(id)?),
        Action::SaveTable {
            id,
            view,
            versions,
            revision,
            edits,
        } => {
            store.save_view_rows(id, revision, &view, edits, &versions)?;
            Value::Null
        }
        Action::Assets { id } => json!(store.assets(id)?),
        Action::Resolve { id, target } => json!(store.resolve_block(id, &target)?),
        Action::Download { id } => {
            let (name, data) = store.attachment(id)?;
            let dir = app.path().download_dir()?.join("obobsang");
            fs::create_dir_all(&dir)?;
            let path = dir.join(name);
            let mut out = fs::File::create_new(&path)?;
            out.write_all(&data)?;
            out.sync_all()?;
            json!(path)
        }
        Action::Daily { book, date } => json!(store.daily(book, &date)?),
        Action::TagOrder { book } => json!(store.tag_order(book)?),
        Action::ReorderTag {
            book,
            label,
            target,
            position,
            token,
        } => json!(store.reorder_tag(book, &label, &target, &position, &token)?),
        Action::PreviewTags { book, change } => json!(store.preview_tags(book, &change)?),
        Action::ApplyTags {
            book,
            change,
            token,
        } => json!(store.apply_tags(book, &change, &token)?),
        Action::UndoTags { token } => json!(store.undo_tags(&token)?),
        Action::Markers { book, tags } => json!(store.markers(book, tags)?),
        Action::Books => json!(store.books()?),
        Action::BookCatalog => json!(store.book_catalog()?),
        Action::ChangeBook {
            book,
            stamp,
            change,
        } => {
            store.change_book(book, &stamp, change)?;
            Value::Null
        }
        Action::EnsureNotebookDocument { book } => json!(store.ensure_notebook_document(book)?),
        Action::AddWorkspaceBook { workspace, name } => {
            json!(store.add_workspace_book(workspace, &name)?)
        }
        Action::RenameBook {
            book,
            expected,
            name,
        } => match store.rename_book(book, &expected, &name) {
            Err(obobsang::Error::Conflict) => {
                return Err(obobsang::Error::Invalid(
                    "其他窗口已修改笔记本名称，请重新打开改名窗口",
                )
                .into());
            }
            result => json!(result?),
        },
        Action::AddBook { name } => json!(store.add_book(&name)?),
        Action::List {
            book,
            trash,
            query,
            offset,
        } => json!(store.list(book, trash, &query, offset)?),
        Action::TabHeads { ids } => json!(store.tab_heads(&ids)?),
        Action::PreviewDuplicate { id, revision, tree } => {
            json!(store.preview_duplicate(id, revision, tree)?)
        }
        Action::Duplicate {
            id,
            revision,
            tree,
            token,
        } => json!(store.duplicate(id, revision, tree, &token)?),
        Action::Get { id } => json!(store.get(id)?),
        Action::Create { book, draft } => json!(store.create(book, draft)?),
        Action::Save {
            id,
            revision,
            draft,
        } => json!(store.save(id, revision, draft)?),
        Action::Trash {
            id,
            revision,
            trash,
        } => {
            store.trash(id, revision, trash)?;
            Value::Null
        }
        Action::Import { book, files } => json!(store.import(book, files)?),
        Action::NativeHistory { book, query } => json!(store.native_history(book, query)?),
        Action::CompareNativeHistory { book, entry } => {
            json!(store.compare_native_history(book, entry)?)
        }
        Action::RestoreNativeHistory { book, entry, token } => {
            json!(store.restore_native_history(book, entry, &token)?)
        }
        Action::History { id } => json!(store.history(id)?),
        Action::Restore {
            id,
            revision,
            version,
        } => json!(store.restore(id, revision, version)?),
        Action::MediaInfo { id, revision, path } => json!(store.media_info(id, revision, &path)?),
        Action::MediaMark {
            id,
            revision,
            path,
            token,
            ms,
            caption,
        } => json!(store.media_mark(id, revision, &path, &token, ms, &caption)?),
        #[cfg(target_os = "linux")]
        Action::PreviewMdFolder { path, to } => json!(store.preview_md_folder(&path, &to)?),
        #[cfg(target_os = "linux")]
        Action::ImportMdFolder { path, to, choice } => {
            json!(store.import_md_folder(&path, &to, &choice)?)
        }
        #[cfg(target_os = "linux")]
        Action::PreviewMdExport { id, revision, tree } => {
            json!(store.preview_md_export(id, revision, tree)?)
        }
        #[cfg(target_os = "linux")]
        Action::ExportMdTree {
            id,
            revision,
            tree,
            choice,
        } => {
            #[cfg(not(feature = "smoke"))]
            let dir = app.path().download_dir()?.join("obobsang");
            #[cfg(feature = "smoke")]
            let dir = profile(app).join("markdown");
            fs::create_dir_all(&dir)?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            let path = dir.join(format!("markdown-{id}-{stamp}.zip"));
            store.export_md_tree(id, revision, tree, &choice, &path)?;
            json!(path)
        }
        Action::PreviewHtml { id, revision, tree } => {
            json!(store.preview_html(id, revision, tree)?)
        }
        Action::ExportHtml {
            id,
            revision,
            options,
        } => {
            let job = store.prepare_html(id, revision, options)?;
            drop(store);
            #[cfg(not(feature = "smoke"))]
            let dir = app.path().download_dir()?.join("obobsang");
            #[cfg(feature = "smoke")]
            let dir = profile(app).join("html");
            json!(job.save(&dir)?)
        }
        Action::Export { id, original } => {
            let (ext, content) = if original {
                ("sy", store.original(id)?)
            } else {
                ("md", store.markdown(id)?)
            };
            let dir = app.path().download_dir()?.join("obobsang");
            fs::create_dir_all(&dir)?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            let path = dir.join(format!("note-{id}-{stamp}.{ext}"));
            let mut f = fs::File::create_new(&path)?;
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
            json!(path)
        }
    })
}

#[tauri::command]
async fn open_note(app: tauri::AppHandle, id: i64) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    tauri::async_runtime::spawn_blocking(move || {
        let state: State<'_, Mutex<Store>> = app.state();
        let note = state
            .lock()
            .map_err(|_| "数据库已锁定")?
            .get(id)
            .map_err(|e| e.to_string())?;
        let label = format!("note-{id}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let title = note
            .title
            .chars()
            .filter(|c| !c.is_control())
            .take(90)
            .collect::<String>();
        WebviewWindowBuilder::new(&app, label, WebviewUrl::App("index.html".into()))
            .title(format!("{title} · obobsang"))
            .inner_size(980., 700.)
            .min_inner_size(760., 480.)
            .disable_drag_drop_handler()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn attach(app: tauri::AppHandle, request: tauri::ipc::Request<'_>) -> Result<i64, String> {
    let header = |key: &str| {
        request
            .headers()
            .get(key)
            .and_then(|v| v.to_str().ok())
            .ok_or("附件信息不完整")
    };
    let id = header("x-note")?.parse().map_err(|_| "无效笔记 ID")?;
    let revision = header("x-revision")?.parse().map_err(|_| "无效版本号")?;
    let name: String = serde_json::from_str(header("x-name")?).map_err(|_| "无效文件名")?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("需要二进制附件".into());
    };
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("文件超过 32 MiB".into());
    }
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state: State<'_, Mutex<Store>> = app.state();
        let db = state.lock().map_err(|_| "数据库已锁定")?;
        db.attach(id, revision, &name, &bytes)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn media_bytes(
    app: tauri::AppHandle,
    id: i64,
    revision: i64,
    path: Vec<usize>,
    token: String,
) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state: State<'_, Mutex<Store>> = app.state();
        let db = state.lock().map_err(|_| "数据库已锁定")?;
        db.media_bytes(id, revision, &path, &token)
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn asset(app: tauri::AppHandle, id: i64) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state: State<'_, Mutex<Store>> = app.state();
        let db = state.lock().map_err(|_| "数据库已锁定")?;
        db.asset_bytes(id)
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn dispatch(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    action: Action,
) -> Result<Value, String> {
    match action {
        Action::FullSearch { request } => {
            let reader = app
                .state::<obobsang::search::Sessions>()
                .open(window.label())
                .map_err(|e| e.to_string())?;
            let path = profile(&app).join("notes.sqlite");
            return tauri::async_runtime::spawn_blocking(move || {
                reader.query(&path, &request).map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| e.to_string())?;
        }
        Action::CancelSearch => {
            app.state::<obobsang::search::Sessions>()
                .close(window.label());
            return Ok(Value::Null);
        }
        _ => (),
    }
    if window.label() != "main"
        && matches!(
            action,
            Action::LaunchTarget | Action::FinishLaunch { .. } | Action::ImportLaunch { .. }
        )
    {
        return Err("请在主窗口处理打开请求".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state: State<'_, Mutex<Store>> = app.state();
        run(&state, window.label(), action, &app).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(feature = "smoke")]
#[tauri::command]
fn finish(app: tauri::AppHandle, error: String) {
    if error.is_empty() {
        if std::env::var("OBOBSANG_TEST_SPACES").as_deref() == Ok("concurrent") {
            // A launched child's stdout is reserved for the readiness handshake.
            eprintln!("SPACE_OK {}", app.state::<Space>().current.id);
        }
        println!("desktop smoke passed");
        app.exit(0);
    } else {
        eprintln!("desktop smoke failed: {error}");
        app.exit(1);
    }
}

fn profile(app: &tauri::AppHandle) -> std::path::PathBuf {
    app.state::<Space>().directory()
}

fn profile_path(default: std::path::PathBuf) -> std::path::PathBuf {
    #[cfg(feature = "smoke")]
    let path = default.join("isolated-smoke");
    #[cfg(not(feature = "smoke"))]
    let path = std::env::var_os("OBOBSANG_PROFILE")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or(default);
    path
}

#[cfg(feature = "smoke")]
#[path = "../tests/fixtures/sync_smoke.rs"]
mod sync_smoke;

#[cfg(feature = "smoke")]
#[tauri::command]
fn change_sync_fixture(source: State<'_, tempfile::TempDir>) -> Result<(), String> {
    sync_smoke::change(source.path()).map_err(|e| e.to_string())
}

#[cfg(feature = "smoke")]
#[tauri::command]
async fn instance_step(step: String) -> Result<(), String> {
    if std::env::var("OBOBSANG_TEST_INSTANCE").as_deref() != Ok("1")
        && std::env::var("OBOBSANG_TEST_SPACES").as_deref() != Ok("concurrent")
    {
        return Err("instance testing disabled".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        println!("INSTANCE {step}");
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        let mut reply = String::new();
        std::io::stdin()
            .read_line(&mut reply)
            .map_err(|e| e.to_string())?;
        if reply.trim_end() != step {
            return Err("unexpected instance test reply".to_owned());
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn main() {
    // The isolated GTK editor never reaches plugins, Tauri or a profile.
    #[cfg(target_os = "linux")]
    if let Some(status) = encrypted_editor::entry() {
        std::process::exit(status);
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == obobsang::plugin_runtime::WORKER_FLAG)
    {
        let status = obobsang::plugin_runtime::worker();
        std::process::exit(if status.is_ok() { 0 } else { 1 });
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == obobsang::math::WORKER_FLAG)
    {
        std::process::exit(if obobsang::math::worker().is_ok() {
            0
        } else {
            1
        });
    }
    let raw_args: Vec<_> = std::env::args_os().skip(1).collect();
    let automatic = spaces::automatic(&raw_args);
    let (target, args) = spaces::parse(raw_args).unwrap_or_else(|error| {
        eprintln!("obobsang: {error}");
        std::process::exit(2);
    });
    let context = tauri::generate_context!();
    #[cfg(target_os = "linux")]
    let (space, ready, _instance) = {
        // Resolve the space before GTK starts. Only requests for this
        // specific database may be forwarded to its existing listener.
        let base = dirs::data_local_dir().unwrap_or_else(|| {
            eprintln!("obobsang: 无法找到本地数据目录");
            std::process::exit(1);
        });
        let base = profile_path(base.join(&context.config().identifier));
        let space = Space::startup(&base, target, automatic).unwrap_or_else(|error| {
            eprintln!("obobsang: {error}");
            std::process::exit(2);
        });
        // Preserve the distinction between a plain launcher request (empty
        // --open) and an explicit workspace switch after stripping its flag.
        let activation = [std::ffi::OsString::from("--open")];
        let forwarded = if automatic {
            activation.as_slice()
        } else {
            &args
        };
        match desktop::claim(&space.directory(), forwarded) {
            Ok(Some(primary)) => (space, primary.ready, primary.listener),
            Ok(None) => {
                desktop_spaces::announce();
                return;
            }
            Err(error) => {
                eprintln!("obobsang: {error}");
                std::process::exit(1);
            }
        }
    };
    let startup = Launch::from_args(args).map_err(|e| e.to_string());
    let builder = tauri::Builder::default()
        .manage(Inbox::new(startup))
        .manage(Sessions::default())
        .manage(Panels::default())
        .manage(obobsang::search::Sessions::default())
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                #[cfg(target_os = "linux")]
                if window.label() == "main"
                    && let Some(service) =
                        window.try_state::<obobsang::repository::automatic::Service>()
                {
                    let _ = service.pair_stop(&service.pair_status().session);
                }
                window.state::<Sessions>().close(window.label());
                window.state::<Panels>().close(window.label());
                window
                    .state::<obobsang::search::Sessions>()
                    .close(window.label());
            }
        });
    #[cfg(feature = "smoke")]
    let builder = builder
        .manage(sync_smoke::fixture().expect("temporary sync workspace"))
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed)
                && window.label() == "main"
                && std::env::var("OBOBSANG_TEST_INSTANCE").as_deref() == Ok("1")
            {
                println!("INSTANCE closed");
                let _ = std::io::stdout().flush();
            }
        })
        .on_page_load(|window, event| {
            if event.event() == tauri::webview::PageLoadEvent::Finished {
                if std::env::var_os("OBOBSANG_TEST_CLIPBOARD_SYSTEM").is_some() {
                    if window.label() == "main" {
                        window
                            .eval(include_str!("../tests/clipboard_system.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_DUPLICATE") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.duplicateFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/duplicate_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_MEDIA") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.mediaFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/media_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_MD_TREE") {
                    window
                        .eval(format!("window.mdTreeFixture={};", json!(path)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/md_tree_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_HTML") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.webFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/web_export_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_PACKAGE") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.packageFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/package_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_THEMES") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.themeFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/themes_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_PLUGIN_STORE") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.packageFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/plugin_store_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_PLUGIN_PANEL") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.panelFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/plugin_panel_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_SETTINGS") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.settingsFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/plugin_settings_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if std::env::var_os("OBOBSANG_TEST_BOOK_STATE").is_some() {
                    if window.label() == "main" {
                        window
                            .eval(include_str!("../tests/book_state_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(fixture) = std::env::var("OBOBSANG_TEST_DOCK") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.dockFixture={};", json!(fixture)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/dock_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(scenario) = std::env::var("OBOBSANG_TEST_REOPEN") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.reopenScenario={};", json!(scenario)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/reopen_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(name) = std::env::var("OBOBSANG_TEST_WORKSPACE_UI") {
                    if window.label() == "main" {
                        let (w, h) = match name.as_str() {
                            "compact" => (760.0, 480.0),
                            "normal" => (1120.0, 760.0),
                            "wide" => (1450.0, 910.0),
                            _ => panic!("Unknown test window size"),
                        };
                        window
                            .window()
                            .set_size(tauri::LogicalSize::new(w, h))
                            .unwrap();
                        window
                            .eval(format!("window.testWindowSize = [{w},{h}]"))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/workspace_ui_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if std::env::var_os("OBOBSANG_TEST_COMMANDS").is_some() {
                    if window.label() == "main" {
                        window
                            .eval(include_str!("../tests/commands_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(scenario) = std::env::var("OBOBSANG_TEST_SPACES") {
                    window
                        .eval(format!("window.spaceScenario={};", json!(scenario)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/spaces_desktop.js"))
                        .unwrap();
                    return;
                }
                if std::env::var("OBOBSANG_TEST_INSTANCE").as_deref() == Ok("1") {
                    if window.label() == "main" {
                        window
                            .eval(include_str!("../tests/instance_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_MERGE") {
                    let source = fs::read_to_string(path).unwrap();
                    window
                        .eval(format!("window.testMergeJSON={};", json!(source)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/merge_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_PAIR") {
                    if window.label() == "main" {
                        let source = fs::read_to_string(path).unwrap();
                        window
                            .eval(format!("window.pairJSON={};", json!(source)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/pair_sync_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_UPDATES") {
                    if window.label() == "main" {
                        let source = fs::read_to_string(path).unwrap();
                        window
                            .eval(format!("window.updatesJSON={};", json!(source)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/sync_updates_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_AUTOMATIC") {
                    if window.label() == "main" {
                        let source = fs::read_to_string(path).unwrap();
                        window
                            .eval(format!("window.automaticJSON={};", json!(source)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/automatic_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_S3") {
                    let source = fs::read_to_string(path).unwrap();
                    window
                        .eval(format!("window.testBucketJSON={};", json!(source)))
                        .unwrap();
                    window.eval(include_str!("../tests/s3_desktop.js")).unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_TRANSFERS") {
                    // Only synthetic, per-run loopback fixtures in a smoke profile.
                    let source = fs::read_to_string(path).unwrap();
                    window
                        .eval(format!("window.testTransferJSON={};", json!(source)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/transfers_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_PLUGIN_EVENTS") {
                    if window.label() == "main" {
                        window
                            .eval(format!("window.eventFixture={};", json!(path)))
                            .unwrap();
                        window
                            .eval(include_str!("../tests/plugin_events_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_EDITOR_PLUGIN") {
                    window
                        .eval(format!("window.editorPluginPath={};", json!(path)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/editor_plugin_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_CARD_ROUND") {
                    window
                        .eval(format!("window.cardRoundFixture={};", json!(path)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/card_round_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_CARD_EDIT") {
                    window
                        .eval(format!("window.cardEditFixture={};", json!(path)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/cardedit_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_NATIVE_HISTORY") {
                    window
                        .eval(format!("window.testNativeHistory={};", json!(path)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/native_history_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_RESOURCE_OPS") {
                    window
                        .eval(format!("window.testResourceOps={};", json!(path)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/resource_ops_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_ASSET_CLEAN") {
                    window
                        .eval(format!("window.testAssetCleanup={};", json!(path)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/asset_cleanup_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_PDF") {
                    window
                        .eval(format!("window.testPDF={};", json!(path)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/pdf_desktop.js"))
                        .unwrap();
                    return;
                }
                if let Ok(scenario) = std::env::var("OBOBSANG_TEST_LAUNCH") {
                    window
                        .eval(format!("window.launchScenario={};", json!(scenario)))
                        .unwrap();
                    window
                        .eval(include_str!("../tests/launch_desktop.js"))
                        .unwrap();
                    return;
                }
                window
                    .eval(format!(
                        "window.testPlugin={};",
                        json!(concat!(
                            env!("CARGO_MANIFEST_DIR"),
                            "/examples/hello-plugin"
                        ))
                    ))
                    .unwrap();
                if let Ok(path) = std::env::var("OBOBSANG_TEST_TEMPLATES") {
                    window
                        .eval(format!("window.testTemplates={};", json!(path)))
                        .unwrap();
                }
                if let Ok(path) = std::env::var("OBOBSANG_TEST_GUIDE") {
                    window
                        .eval(format!("window.testGuide={};", json!(path)))
                        .unwrap();
                    if std::env::var_os("OBOBSANG_TEST_DATE").is_some() {
                        window.eval("window.testDate=true").unwrap();
                    }
                }
                if std::env::var_os("OBOBSANG_TEST_OCR").is_some() {
                    use base64::Engine;
                    let data = base64::engine::general_purpose::STANDARD
                        .encode(include_bytes!("../tests/fixtures/ocr-mixed.png"));
                    window
                        .eval(format!("window.testOCR={};", json!(data)))
                        .unwrap();
                }
                window
                    .eval(format!(
                        "window.testLocalSync={};",
                        json!(window.state::<tempfile::TempDir>().path())
                    ))
                    .unwrap();
                if std::env::var_os("OBOBSANG_TEST_SYNC_MOVES").is_some() {
                    if window.label() == "main" {
                        window
                            .eval(include_str!("../tests/sync_moves_desktop.js"))
                            .unwrap();
                    }
                    return;
                }
                window
                    .eval(include_str!("../tests/sync_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/graph_navigation_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/search_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/paragraph_desktop.js"))
                    .unwrap();
                window
                    .eval(format!(
                        "window.nestedSource={};{}",
                        json!(include_str!("../tests/fixtures/nested.sy")),
                        include_str!("../tests/nested_desktop.js")
                    ))
                    .unwrap();
                window
                    .eval(format!(
                        "window.testLive={};",
                        include_str!("../tests/fixtures/live.sy")
                    ))
                    .unwrap();
                window
                    .eval(include_str!("../tests/live_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/clipboard_desktop.js"))
                    .unwrap();
                window
                    .eval(format!(
                        "window.testOutline={};",
                        include_str!("../tests/fixtures/outline.sy")
                    ))
                    .unwrap();
                window
                    .eval(include_str!("../tests/outline_desktop.js"))
                    .unwrap();
                window
                    .eval(format!(
                        "window.testObjects={};",
                        include_str!("../tests/fixtures/objects.sy")
                    ))
                    .unwrap();
                window
                    .eval(include_str!("../tests/inline_object_desktop.js"))
                    .unwrap();
                window
                    .eval(format!(
                        "window.testSlash={};",
                        include_str!("../tests/fixtures/slash.sy")
                    ))
                    .unwrap();
                window
                    .eval(include_str!("../tests/slash_desktop.js"))
                    .unwrap();
                window
                    .eval(format!(
                        "window.testSource={};",
                        include_str!("../tests/fixtures/source.sy")
                    ))
                    .unwrap();
                window
                    .eval(include_str!("../tests/cross_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/source_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/table_spans_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/tag_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_group_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_filter_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_nested_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_date_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_option_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_fields_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_row_flow_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_create_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_manage_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_field_change_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_formula_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_visual_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_related_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/av_relation_desktop.js"))
                    .unwrap();
                window
                    .eval(include_str!("../tests/notebook_desktop.js"))
                    .unwrap();
                window.eval(include_str!("../tests/desktop.js")).unwrap();
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_note,
            dispatch,
            attach,
            asset,
            media_bytes,
            finish,
            instance_step,
            change_sync_fixture
        ]);
    #[cfg(not(feature = "smoke"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        open_note,
        dispatch,
        attach,
        asset,
        media_bytes
    ]);
    builder
        .setup(move |app| {
            let base = profile_path(app.path().app_local_data_dir()?);
            #[cfg(target_os = "linux")]
            if base.canonicalize()? != space.base() {
                return Err("配置目录与启动项不一致".into());
            }
            #[cfg(not(target_os = "linux"))]
            let space = Space::startup(&base, target, automatic)?;
            let store = space.open_store()?;
            #[cfg(target_os = "linux")]
            app.manage(obobsang::repository::automatic::Service::new(
                space.directory(),
                space.current.name.clone(),
                space.current.id.clone(),
            ));
            app.manage(space);
            app.manage(Mutex::new(store));
            #[cfg(target_os = "linux")]
            ready.send(app.handle().clone())?;
            desktop_spaces::announce();
            Ok(())
        })
        .build(context)
        .expect("无法启动 obobsang")
        .run(|_app, _event| {
            #[cfg(target_os = "linux")]
            if matches!(_event, tauri::RunEvent::Exit)
                && let Some(service) = _app.try_state::<obobsang::repository::automatic::Service>()
            {
                service.shutdown();
            }
        });
}
