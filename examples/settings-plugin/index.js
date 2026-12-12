const {Plugin,Setting,showMessage} = require("siyuan");
module.exports = class extends Plugin {
    async onload() {
        const saved = await this.loadData("prefs.json") || {who:"朋友",emoji:false,tone:"hello",note:""};
        let who,emoji,tone,note;
        this.setting = new Setting({
            confirmCallback:async () => {
                await this.saveData("prefs.json",{
                    who:who.value,emoji:emoji.checked,tone:tone.value,note:note.value,
                });
            }
        });
        this.setting.addItem({title:this.i18n.who,description:"用于本地问候消息",createActionElement(){
            who=document.createElement("input");
            who.value=saved.who;
            return who;
        }});
        this.setting.addItem({title:this.i18n.emoji,createActionElement(){
            emoji=document.createElement("input");
            emoji.type="checkbox";
            emoji.checked=saved.emoji;
            return emoji;
        }});
        this.setting.addItem({title:this.i18n.tone,createActionElement(){
            tone=document.createElement("select");
            for(const [key,label] of [["hello","你好"],["welcome","欢迎"]]) {
                const option=document.createElement("option");
                option.value=key;
                option.textContent=label;
                tone.appendChild(option);
            }
            tone.value=saved.tone;
            return tone;
        }});
        this.setting.addItem({title:this.i18n.note,createActionElement(){
            note=document.createElement("textarea");
            note.value=saved.note;
            return note;
        }});
        this.addCommand({langKey:"greet",when:ctx=>ctx.focus==="global",
            enabled:()=>Boolean(saved.who),
            execute:()=>showMessage((saved.tone==="hello"?"你好":"欢迎")+"，"+saved.who+
                (saved.emoji?" 🌷":"")+(saved.note?"\n"+saved.note:""))});
    }
};
