const {Plugin, getActiveEditor, insertContent, showMessage} = require("siyuan");

module.exports = class SelectionTools extends Plugin {
    onload() {
        this.addCommand({langKey:"quote",editorCallback(_protyle, context) {
            const text=context.range?.toString();
            if (!text) return showMessage("请先选中文字。");
            insertContent({data:"「"+text+"」",editor:getActiveEditor(),range:context.range});
        }});
        this.addCommand({langKey:"caps",editorCallback() {
            const text=getSelection()?.toString();
            if (!text) return showMessage("请先选中文字。");
            insertContent({data:text.toUpperCase()});
        }});
        this.addCommand({langKey:"marker",editorCallback() {
            if (!getSelection()?.isCollapsed) return showMessage("请先把光标移至插入位置。");
            getActiveEditor().insert("【待核对】");
        }});
    }
};
