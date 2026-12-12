// Exercise the editor's original empty-paragraph Markdown templates and
// bundled Lute / KaTeX serializers without opening a browser or user data.
const {join} = require("node:path");
const {readFileSync} = require("node:fs");
const {createRequire} = require("node:module");
const app = process.argv[2];
const ts = createRequire(join(app,"package.json"))("typescript");
require(join(app, "stage/protyle/js/lute/lute.min.js"));
const katex = require(join(app, "stage/protyle/js/katex/katex.min.js"));
const transaction = readFileSync(join(app,"src/protyle/wysiwyg/transaction.ts"),"utf8");
const source = transaction.slice(transaction.indexOf("const getEmptyParagraphTargetMarkdown ="),
    transaction.indexOf("export const turnEmptyParagraphsIntoTransaction ="));
const js = ts.transpileModule(source, {compilerOptions:{target: ts.ScriptTarget.ES2022}}).outputText;
const markdown = new Function("window", "Constants", js+";return getEmptyParagraphTargetMarkdown;")(
    {siyuan:{storage:{}}}, {SIYUAN_RENDER_CODE_LANGUAGES:[]});
const lute = Lute.New();
for (const key of ["TextMark", "KramdownIAL", "Spin", "ProtyleWYSIWYG"]) lute["Set" + key](true);
lute.SetYamlFrontMatter(false);
const blank = readFileSync(0, "utf8");
const blocks = ["code","math","table","line"].map(type=>{
    const dom = lute.SpinBlockDOM(blank.replace('spellcheck="false">', ()=>'spellcheck="false">'+markdown(type)));
    return type === "table" ? dom.replaceAll("<col />", '<col style="min-width: 60px;">').replaceAll("<wbr>", "") : dom;
});
const cache = displayMode=>katex.renderToString("x^2+y^2=z^2",{displayMode, output:"html",trust:false});
process.stdout.write(JSON.stringify({blocks, display:cache(true), inline:cache(false)}));
