const {Plugin, showMessage} = require("siyuan");

module.exports = class Hello extends Plugin {
    onload() {
        this.addCommand({
            langKey: "hello",
            callback: () => showMessage("你好，来自 " + this.name)
        });
    }
};
