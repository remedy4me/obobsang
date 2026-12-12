const {Plugin, insertContent, showMessage} = require("siyuan");

module.exports = class SelectionMenus extends Plugin {
    onload() {
        const quote = (_protyle, context) => {
            const range = context.range;
            if (range && !range.collapsed) insertContent({data:"「"+range.toString()+"」", range});
        };
        this.addCommand({langKey:"quote", editorCallback:quote});
        this.content = ({detail}) => {
            const {menu, protyle, range} = detail;
            menu.addItem({label:this.i18n.tools, submenu:[
                {label:this.i18n.upper, disabled:range.collapsed,
                    click:()=>{insertContent({data:range.toString().toUpperCase(), range});}}
            ]});
            menu.addItem({index:0, label:this.i18n.quote, disabled:range.collapsed,
                click:()=>quote(protyle, detail)});
            menu.addSeparator(1);
        };
        this.block = ({detail}) => {
            const {menu, blockElements, protyle} = detail;
            if (blockElements.length !== 1) return;
            const block = blockElements[0];
            const id = block.getAttribute("data-node-id");
            menu.addItem({label:this.i18n.info, click:()=>{
                showMessage(block.dataset.type+" · "+id);
            }});
            const range = protyle.toolbar?.range;
            // Require a whole text selection in the native editor too.
            if (!range || range.collapsed || range.toString() !== block.textContent) return;
            menu.addItem({label:this.i18n.review, click:()=>{
                insertContent({data:"【待核对】"+range.toString(), range});
            }});
        };
        this.eventBus.on("open-menu-content", this.content);
        this.eventBus.on("click-blockicon", this.block);
    }
    onunload() {
        this.eventBus.off("open-menu-content", this.content);
        this.eventBus.off("click-blockicon", this.block);
    }
};
