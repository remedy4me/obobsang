// Use literal module names and the WebView's own module cache. Invocations
// stay in the same serialized action as editor saves and dialog transitions.
// Do not lazily load the startup path (settings, shortcuts, or launch events).
export const openTable = async (...args) => (await import("./table.js")).openTable(...args);
export const openCards = async (...args) => (await import("./cards.js")).openCards(...args);
export const openPlugins = async (...args) => (await import("./plugins.js")).openPlugins(...args);
export const openRepository = async (...args) => (await import("./repository.js")).openRepository(...args);
export const openTagManager = async (...args) => (await import("./tag-manager.js")).openTagManager(...args);
export const openLocalSync = async (...args) => (await import("./local_sync.js")).openLocalSync(...args);
export const openNativeHistory = async (...args) => (await import("./native-history.js")).openNativeHistory(...args);
export const openReferences = async (...args) => (await import("./references.js")).openReferences(...args);
export const openGraph = async (...args) => (await import("./graph.js")).openGraph(...args);
export const openSearch = async (...args) => (await import("./search.js")).openSearch(...args);
export const assetReport = async (...args) => (await import("./asset-report.js")).assetReport(...args);
export const insertDatabase = async (...args) => (await import("./av-create.js")).insertDatabase(...args);
export const duplicateDocument = async (...args) => (await import("./duplicate.js")).duplicateDocument(...args);
export const markdownTransfer = async (...args) => (await import("./md-tree.js")).markdownTransfer(...args);
export const exportDocument = async (...args) => (await import("./web-export.js")).exportDocument(...args);
export const openPDF = async (...args) => (await import("./pdf.js")).openPDF(...args);
export const manageBooks = async (...args) => (await import("./book-state.js")).manageBooks(...args);
