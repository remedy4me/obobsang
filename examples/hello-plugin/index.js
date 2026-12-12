const {Plugin, showMessage} = require("siyuan");

module.exports = class Hello extends Plugin {
    async onload() {
        const key = "greeting.json";
        const previous = await this.loadData(key);
        this.addCommand({
            langKey: "hello",
            callback: async () => {
                const count = (previous.count || 0) + 1;
                await this.saveData(key,{count});
                showMessage("你好，来自 " + this.name + " · 第 " + count + " 次问候");
            }
        });
        this.addCommand({
            langKey: "reset",
            callback: async () => {
                await this.removeData(key);
                showMessage("问候计数已重置");
            }
        });
    }
};
