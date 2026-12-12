// Small display-only scanner. Never run source text, apply language-provided
// styles or change the text used for copying, editing and searching.
const script = new Set("js javascript ts typescript jsx tsx rust rs go golang c cpp c++ c# cs java kotlin swift".split(" "));
const python = new Set(["python","py"]);
const shell = new Set(["sh","bash","zsh","shell"]);
const keywords = new Set(("as async await break case catch class const continue default do else enum export extends false finally for from function if implements import in instanceof interface let new null of private protected public return static super switch this throw true try typeof undefined var void while yield "+
    "fn use mod trait where move impl pub mut self struct type macro_rules match ref unsafe crate loop dyn super extern abstract final override val fun "+
    "int bool long double float char unsigned struct auto namespace using package func defer go select range map chan nil fallthrough "+
    "def pass and or not lambda is None False True with elif except assert global raise del nonlocal then fi done esac until local").split(" "));
const sql=new Set("SELECT FROM WHERE INSERT UPDATE DELETE JOIN INNER LEFT RIGHT GROUP BY ORDER DESC ASC ON DISTINCT AS AND OR NOT IN NULL COUNT INTO VALUES CREATE TABLE DROP PRIMARY KEY LIMIT OFFSET UNION HAVING CASE WHEN THEN ELSE END WITH TRUE FALSE".split(" "));
const ident=/[a-zA-Z_][a-zA-Z_0-9]*/y;
const number=/(?:0[xX][a-fA-F0-9]+|0[bB][01]+|[0-9][0-9_]*(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?)/y;
const punctuation=/[A-Za-z_0-9'"\x60#/\-]/g;
const newline=/[\n\r]/g;

function tokens(text,lang,limit) {
    const out=[];
    const slash=script.has(lang);
    const hash=python.has(lang)||shell.has(lang);
    const db=lang==="sql";
    const json=lang==="json";
    if (!slash && !hash && !db && !json) return out;
    let i=0;
    while(i<text.length) {
        punctuation.lastIndex=i;
        const next=punctuation.exec(text);
        if(!next)break;
        const at=next.index, ch=text[at];
        let kind="";
        i=at+1;
        if ((hash && ch==="#") || (slash && text.startsWith("//",at)) || (db && text.startsWith("--",at))) {
            newline.lastIndex=i;
            i=newline.exec(text)?.index ?? text.length;
            kind="comment";
        } else if ((db || slash) && text.startsWith("/*",at)) {
            const end=text.indexOf("*/",at+2);
            i=end<0 ? text.length : end+2;
            kind="comment";
        } else if (ch==='"' || (!json && (ch==="'" || ch==="\x60"))) {
            while (i<text.length) {
                const c=text[i++];
                if(c==="\\") { if (i<text.length)i++; }
                else if(c===ch || (ch!=="\x60" && (c==="\r" || c==="\n")))break;
            }
            kind="string";
        } else if (ch>="0" && ch<="9") {
            number.lastIndex=at;
            number.exec(text);
            i=number.lastIndex;
            kind="number";
        } else if (/[a-zA-Z_]/.test(ch)) {
            ident.lastIndex=at;
            const [word]=ident.exec(text);
            i=ident.lastIndex;
            if(db ? sql.has(word.toUpperCase()) : json ? ["true","false","null"].includes(word) : keywords.has(word))kind="keyword";
        }
        if(kind){
            if(out.length>=limit)return [];
            out.push([at,i,kind]);
        }
    }
    return out;
}

export function highlightCode(code,language,budget={left:1200}){
    if(!code || code.isContentEditable || code.closest("[contenteditable]") || code.childElementCount)return;
    const pre=code.parentElement;
    if(pre?.tagName!=="PRE")return;
    pre.classList.add("themed-code");
    if(!language || language.length>40 || !budget.left)return;
    const source=code.textContent;
    if(!source || source.length>65536)return;
    const spans=tokens(source,language.toLowerCase(),Math.min(1200,budget.left));
    if(!spans.length)return;
    budget.left-=spans.length;
    const fragment=document.createDocumentFragment();
    let offset=0;
    for(const [start,end,kind] of spans){
        if(start>offset) fragment.append(source.slice(offset,start));
        const token=document.createElement("span");
        token.className="syntax-"+kind;
        token.textContent=source.slice(start,end);
        fragment.append(token);
        offset=end;
    }
    if(offset<source.length)fragment.append(source.slice(offset));
    code.replaceChildren(fragment);
}
