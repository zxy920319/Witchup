// Build-time only. Record the locked dependency set, including build tools.
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
const metadata = JSON.parse(execFileSync("cargo",
  ["metadata","--offline","--locked","--format-version","1","--filter-platform","x86_64-pc-windows-msvc"],
  {encoding:"utf8", maxBuffer:32*1024*1024}));
const records=[];
const add=(name,version,license,root,source)=>{
  const notices=readdirSync(root,{withFileTypes:true})
    .filter(x=>x.isFile() && /^(licen[sc]e|notice|copyright|copying)([._-]|$)/i.test(x.name))
    .map(x=>readFileSync(join(root,x.name),"utf8"));
  records.push([name+" "+version,license||"See included license",source,...notices].join("\n"));
};
for(const p of metadata.packages){
  if(p.source)add(p.name,p.version,p.license,dirname(p.manifest_path),
     "https://crates.io/crates/"+p.name+"/"+p.version);
}
const lock=JSON.parse(readFileSync("desktop/ui/package-lock.json","utf8"));
for(const [path,p] of Object.entries(lock.packages)){
  if(!path||p.dev)continue;
  const name=path.split("node_modules/").pop();
  add(name,p.version,p.license,join("desktop/ui",path),"https://www.npmjs.com/package/"+name+"/v/"+p.version);
}
writeFileSync(process.argv[2],[
  "Witchup Desktop dependency inventory. Includes build dependencies.",
  readFileSync("desktop/core/THIRD_PARTY.md","utf8"),...records.sort()
].join("\n\n-------------------------------------------------\n\n"));
