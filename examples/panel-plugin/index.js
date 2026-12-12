const {Plugin, Menu, openTab, showMessage} = require("siyuan");
const FILE = "reading.json";

module.exports = class Reading extends Plugin {
    async onload() {
        const labels = this.i18n;
        const saved = await this.loadData(FILE);
        let count = Number.isSafeInteger(saved?.count) ? saved.count : 0;
        const summary = () => labels.total.replace("{n}", String(count));
        const change = async delta => {
            if (delta === 0) {
                await this.removeData(FILE);
                count = 0;
            } else {
                const next = Math.max(0, count + delta);
                await this.saveData(FILE, {count:next});
                count = next;
            }
            showMessage(summary());
        };
        const render = custom => {
            const title = document.createElement("h3");
            title.textContent = custom.data.label;
            const total = document.createElement("p");
            total.textContent = summary();
            const add = document.createElement("button");
            add.textContent = labels.add;
            add.addEventListener("click", async () => {
                await change(1);
                total.textContent = summary();
            });
            custom.element.replaceChildren(title, total, add);
        };
        this.addCommand({langKey:"status", callback:() => showMessage(summary())});
        this.addTab({
            type:"details",
            init() { render(this); }
        });
        this.addDock({
            id:"reading-count", type:"reading",
            config:{title:labels.dock,icon:"iconBook",position:"RightTop",size:{width:280,height:360}},
            data:{label:labels.title},
            init(custom) { render(custom); }
        });
        this.addTopBar({
            id:"library", title:labels.title, icon:"iconBook", position:"right",
            callback:event => {
                const menu = new Menu(this.name+"-menu");
                menu.addItem({label:labels.details, click:async () => {
                    await openTab({app:this.app,custom:{title:labels.details,icon:"iconBook",
                        id:this.name+"details",data:{label:labels.details}}});
                }});
                menu.addSeparator();
                menu.addItem({label:labels.quick, type:"submenu", submenu:[
                    {label:labels.add, click:() => change(1)},
                    {label:labels.subtract, disabled:count===0, click:() => change(-1)}
                ]});
                const rect = event.currentTarget.getBoundingClientRect();
                menu.open({x:rect.left,y:rect.bottom});
            },
            contextMenu:menu => {
                menu.addItem({label:labels.reset, disabled:count===0, click:() => change(0)});
            },
        });
    }
};
