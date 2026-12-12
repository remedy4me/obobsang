// Run the upstream upload result reader and image markup branch, with no GUI.
import {readFileSync} from "node:fs";
import {join} from "node:path";
import {createRequire} from "node:module";
import assert from "node:assert/strict";
const app=process.argv[2], ts=createRequire(join(app,"package.json"))("typescript");
const read=path=>readFileSync(join(app,"src",path+".ts"),"utf8");
const constants=read("constants");
const mime=["AUDIO","IMAGE","VIDEO"].map(type=>{
    const name="SIYUAN_ASSETS_"+type;
    return name+":"+constants.match(new RegExp(name+": string\\[\\] = (\\[.*?\\]);"))[1];
});
const code=[
    "const Constants={"+mime.join(",")+"};",
    read("util/escape"),read("util/imageURL"),read("protyle/upload/uploadResult"),
    read("asset/renderAssets").replace(/^import .*$/gm,""),
].join("\n");
const js=ts.transpileModule(code,{compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}}).outputText;
const api=await import("data:text/javascript;base64,"+Buffer.from(js).toString("base64"));
const response=readFileSync(0,"utf8"), files=[{name:"image.png"},{name:"image.png"}];
const result=api.getAssetUploadResult(response,{kind:"files",files});
assert.equal(result.status,"success");
const paths=api.getCompleteAssetUploadPathsByInput(files.length,result);
assert.equal(paths.length,2);
assert.notEqual(paths[0],paths[1]);
assert.equal(paths[1],result.succMap["image.png"]);
process.stdout.write(api.genAssetHTML(".png",paths[0],"image","image.png"));
