import assert from 'node:assert/strict';
import {existsSync,mkdtempSync,mkdirSync,readFileSync,rmSync,writeFileSync,chmodSync,statSync,copyFileSync,cpSync} from 'node:fs';
import {execFileSync,spawn,spawnSync} from 'node:child_process';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import test from 'node:test';
import {assembleRuntime,stageLinuxAssociations,stageLegacyUpdate,auditRuntime,extractSourceCommit,bundledExamplePath,checkProjectContainer,collectNotices,isNoticeFile,mcpSmoke,MCP_SMOKE_EXAMPLE,peImports,runtimeExecutable,rustBuildArgs,stagePortableResources,stageSourceSupport,validateExamples,validateBundledLibrary,verifyWindowsIcon} from './native-package.mjs';
import {windowsImageFixture} from './windows-image.fixture.mjs';
import {readdirSync} from 'node:fs';
import {createHash} from 'node:crypto';

const asset=name=>readFileSync(new URL('../assets/branding/app/'+name,import.meta.url));
const formats=[
  {name:'Dxf',uti:'com.autodesk.dxf',mime:'image/vnd.dxf',extensions:['dxf'],id:3},
  {name:'Step',uti:'org.iso.step',compatible:'com.bambulab.step',mime:'model/step',extensions:['step','stp'],id:4},
  {name:'ThreeMf',uti:'org.3mfconsortium.3mf',compatible:'com.bambulab.3mf',mime:'model/3mf',extensions:['3mf'],id:5},
  {name:'Obj',uti:'public.geometry-definition-format',mime:'model/obj',extensions:['obj'],id:6},
];
const icons=['Project',...formats.map(format=>format.name)];
test('each document format has distinct artwork',()=>{
  for(const ext of ['png','icns','ico']){
    const hashes=icons.map(name=>createHash('sha256').update(asset(`${name}Icon.${ext}`)).digest('hex'));
    assert.equal(new Set(hashes).size,icons.length);
  }
});
for(const name of icons)test(`${name} icons have native file manager sizes`,()=>{
  const icns=asset(name+'Icon.icns');
  assert.equal(icns.toString('ascii',0,4),'icns');
  assert.equal(icns.readUInt32BE(4),icns.length);
  assert(!icns.equals(asset('AppIcon.icns')));
  function checkPng(bytes,size){
    assert.equal(bytes.toString('hex',0,8),'89504e470d0a1a0a');
    assert.equal(bytes.readUInt32BE(16),size);
    assert.equal(bytes.readUInt32BE(20),size);
  }
  checkPng(asset(name+'Icon.png'),512);
  assert(!asset(name+'Icon.png').equals(asset('toskcad.png')));
  const ico=asset(name+'Icon.ico');
  assert(!ico.equals(asset('AppIcon.ico')));
  assert.equal(ico.readUInt16LE(0),0);
  assert.equal(ico.readUInt16LE(2),1);
  const sizes=[16,24,32,48,64,128,256];
  assert.equal(ico.readUInt16LE(4),sizes.length);
  for(const [index,size] of sizes.entries()){
    const entry=6+index*16;
    assert.equal(ico[entry]||256,size);
    assert.equal(ico[entry+1]||256,size);
    const start=ico.readUInt32LE(entry+12);
    checkPng(ico.subarray(start,start+ico.readUInt32LE(entry+8)),size);
  }
});

// Use a real Mach-O to exercise native executable signing. This fixture never
// creates a window and is not an application runtime or a shipped product.
function executableFixture(directory){
  const binary=join(directory,'fixture');
  if(process.platform==='darwin')execFileSync('xcrun',['clang','-x','c','-o',binary,'-'],{input:'int main(void) { return 0; }\n'});
  else{writeFileSync(binary,'layout fixture only');chmodSync(binary,0o755);}
  return binary;
}

test('all runtime resources and source instructions use the owned Rust kernel',()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-rust-layout-'));
  try{
    const stage=join(directory,'runtime'),source=join(directory,'source');
    const layout=assembleRuntime(stage,executableFixture(directory),'1.2.3');
    for(const name of ['native-dependencies.json','OCCT-LICENSE-LGPL-2.1.txt','OCCT-LGPL-EXCEPTION.txt']){
      assert(!existsSync(join(layout.resources,name)),name);
    }
    assert(existsSync(join(layout.resources,'examples/examples.json')));
    assert(existsSync(join(layout.resources,'library/library.json')));
    assert.match(readFileSync(join(stage,'README.txt'),'utf8'),/ToskCAD Rust kernel/);
    mkdirSync(source);
    const commit='a'.repeat(40);
    stageSourceSupport(source,commit,'1.2.3');
    const reproduction=readFileSync(join(source,'SOURCE-REPRODUCTION.md'),'utf8');
    assert(reproduction.includes(`Source commit: ${commit}`));
    assert.deepEqual(rustBuildArgs,['--workspace','--release','--locked']);
    assert(reproduction.includes(`cargo build ${rustBuildArgs.join(' ')} --offline`));
    assert(!reproduction.includes('foundation-deps'));
    const native=join(source,'artifacts/native-deps');
    assert(!existsSync(native));
    mkdirSync(native,{recursive:true});
    assert.throws(()=>stageSourceSupport(source,commit,'1.2.3'),/native dependency assets/);
  }finally{rmSync(directory,{recursive:true,force:true});}
});

test('standalone Windows sources include the exact runtime resources and dependency notices',()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-portable-source-'));
  try{
    for(const entry of ['library','examples','LICENSE','assets/branding/app/AppIcon.ico','crates/multicad-core/fonts']){
      cpSync(new URL('../'+entry,import.meta.url),join(directory,entry),{recursive:true});
    }
    const dependency=join(directory,'dependency');mkdirSync(dependency);
    writeFileSync(join(dependency,'LICENSE'),'Corresponding dependency notice');
    const metadata={packages:[{source:'registry+https://example.invalid',name:'dependency',version:'1.0.0',license:'MIT',manifest_path:join(dependency,'Cargo.toml')}]};
    const resources=stagePortableResources(directory,metadata);
    assert.equal(resources,join(directory,'portable-resources'));
    assert.equal(validateBundledLibrary(join(resources,'library')).projects.length,validateBundledLibrary().projects.length);
    assert.deepEqual(validateExamples(join(resources,'examples')),validateExamples());
    assert.deepEqual(readFileSync(join(resources,'AppIcon.ico')),readFileSync(new URL('../assets/branding/app/AppIcon.ico',import.meta.url)));
    assert.match(readFileSync(join(resources,'LICENSE'),'utf8'),/GNU GENERAL PUBLIC LICENSE/);
    assert.equal(readFileSync(join(resources,'third-party/dependency-1.0.0/LICENSE'),'utf8'),'Corresponding dependency notice');
    assert.equal(JSON.parse(readFileSync(join(resources,'third-party.json'),'utf8'))[0].license,'MIT');
  }finally{rmSync(directory,{recursive:true,force:true});}
});

test('hardware packaging refuses damaged data, missing notices, duplicate IDs and escaping paths',()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-hardware-package-'));
  try{
    cpSync(new URL('../library/',import.meta.url),directory,{recursive:true});
    const path=join(directory,'library.json'),original=readFileSync(path,'utf8');
    const change=fn=>{const value=JSON.parse(original);fn(value);writeFileSync(path,JSON.stringify(value));};
    assert.equal(validateBundledLibrary(directory).projects.length,183);
    change(m=>{m.entries[0].file='../bearing.tcd';});
    assert.throws(()=>validateBundledLibrary(directory),/Invalid.*Library/);
    change(m=>{m.entries[1].document=m.entries[0].document;});
    assert.throws(()=>validateBundledLibrary(directory),/duplicate.*Library/);
    change(m=>{m.entries[0].sha256='0'.repeat(64);});
    assert.throws(()=>validateBundledLibrary(directory),/checksum mismatch/);
    change(m=>{m.requires=m.requires.filter(x=>!x.endsWith('COPYING.LESSER'));});
    assert.throws(()=>validateBundledLibrary(directory),/notice\/source closure/);
    change(m=>{m.requires=m.requires.filter(x=>!x.endsWith('WASHER-NOTICES.md'));});
    assert.throws(()=>validateBundledLibrary(directory),/notice\/source closure/);
    writeFileSync(path,original);
    const washerSource=join(directory,'sources/bolts/washer.blt'),washerBytes=readFileSync(washerSource);
    writeFileSync(washerSource,'changed washer reference');
    assert.throws(()=>validateBundledLibrary(directory),/washer reference license\/hash/);
    writeFileSync(washerSource,washerBytes);
    change(m=>{m.requires=m.requires.filter(x=>!x.endsWith('MACHINE-SCREW-NOTICES.md'));});
    assert.throws(()=>validateBundledLibrary(directory),/notice\/source closure/);
    writeFileSync(path,original);
    const screwSource=join(directory,'sources/bolts/hex_socket.blt'),screwBytes=readFileSync(screwSource);
    writeFileSync(screwSource,'changed screw reference');
    assert.throws(()=>validateBundledLibrary(directory),/machine screw source license\/hash/);
    writeFileSync(screwSource,screwBytes);
    change(m=>{m.requires=m.requires.filter(x=>!x.endsWith('SCREW-PROFILE-NOTICES.md'));});
    assert.throws(()=>validateBundledLibrary(directory),/notice\/source closure/);
    writeFileSync(path,original);
    const screwCuration=join(directory,'machine-screws-curation.json'),screwCurationBytes=readFileSync(screwCuration);
    const changeProfiles=fn=>{const value=JSON.parse(screwCurationBytes);fn(value);writeFileSync(screwCuration,JSON.stringify(value));};
    changeProfiles(c=>{c.profile_entries[0].file='missing.tcd';});
    assert.throws(()=>validateBundledLibrary(directory),/profile project\/source closure/);
    changeProfiles(c=>{c.profile_entries[0].source_facts.verification.source_sha256='0'.repeat(64);});
    assert.throws(()=>validateBundledLibrary(directory),/profile project\/source closure/);
    changeProfiles(c=>{c.profile_coverage[0].entry_id='unknown';});
    assert.throws(()=>validateBundledLibrary(directory),/profile coverage/);
    changeProfiles(c=>{c.profile_coverage[1]={...c.profile_coverage[0]};});
    assert.throws(()=>validateBundledLibrary(directory),/profile coverage/);
    writeFileSync(screwCuration,screwCurationBytes);
    change(m=>{m.requires=m.requires.filter(x=>!x.endsWith('NUT-NOTICES.md'));});
    assert.throws(()=>validateBundledLibrary(directory),/notice\/source closure/);
    writeFileSync(path,original);
    const nutSource=join(directory,'sources/bolts/nut.blt'),nutBytes=readFileSync(nutSource);
    writeFileSync(nutSource,'changed nut reference');
    assert.throws(()=>validateBundledLibrary(directory),/nut reference license\/hash/);
    writeFileSync(nutSource,nutBytes);
    const nutCuration=join(directory,'nuts-curation.json'),nutCurationBytes=readFileSync(nutCuration);
    const changedNuts=JSON.parse(nutCurationBytes);changedNuts.data_license='unverified';
    writeFileSync(nutCuration,JSON.stringify(changedNuts));
    assert.throws(()=>validateBundledLibrary(directory),/nut reference license\/hash/);
    writeFileSync(nutCuration,nutCurationBytes);
    for(const missing of ['WOOD-SCREW-NOTICES.md','source-ledger.json','wood-screws-curation.json']){
      change(m=>{m.requires=m.requires.filter(x=>!x.endsWith(missing));});
      assert.throws(()=>validateBundledLibrary(directory),/notice\/source closure/);
      writeFileSync(path,original);
    }
    const woodPath=join(directory,'wood-screws-curation.json'),woodBytes=readFileSync(woodPath);
    const changeWood=fn=>{const value=JSON.parse(woodBytes);fn(value);writeFileSync(woodPath,JSON.stringify(value));};
    changeWood(c=>{c.entries[0].file='missing.tcd';});
    assert.throws(()=>validateBundledLibrary(directory),/wood project\/source closure/);
    changeWood(c=>{c.entries[0].head.height_nominal_mm=3.1;});
    assert.throws(()=>validateBundledLibrary(directory),/wood project\/source closure/);
    changeWood(c=>{c.entries[0].minimum_thread_extent_ratio=1;});
    assert.throws(()=>validateBundledLibrary(directory),/wood project\/source closure/);
    changeWood(c=>{c.entries[0].v_reference.metric_fit='6g';});
    assert.throws(()=>validateBundledLibrary(directory),/wood project\/source closure/);
    changeWood(c=>{c.coverage.find(r=>r.status==='supported').entry_ids.pop();});
    assert.throws(()=>validateBundledLibrary(directory),/wood coverage/);
    changeWood(c=>{c.coverage[1]={...c.coverage[0]};});
    assert.throws(()=>validateBundledLibrary(directory),/wood coverage/);
    changeWood(c=>{c.sources[0].sha256='0'.repeat(64);});
    assert.throws(()=>validateBundledLibrary(directory),/wood source reference/);
    changeWood(c=>{c.sources[0].url='https://example.invalid/other.pdf';});
    assert.throws(()=>validateBundledLibrary(directory),/wood source reference/);
    changeWood(c=>{c.representation='modeled';});
    assert.throws(()=>validateBundledLibrary(directory),/wood screw curation/);
    changeWood(c=>{c.excluded_families[0].status='supported';});
    assert.throws(()=>validateBundledLibrary(directory),/wood exclusions/);
    writeFileSync(woodPath,woodBytes);
    const ledgerPath=join(directory,'sources/wood-screws/source-ledger.json'),ledgerBytes=readFileSync(ledgerPath);
    const badLedger=JSON.parse(ledgerBytes);badLedger.sources[0].role='Different provenance';
    writeFileSync(ledgerPath,JSON.stringify(badLedger));
    assert.throws(()=>validateBundledLibrary(directory),/wood source ledger differs/);
    writeFileSync(ledgerPath,ledgerBytes);
    change(m=>{m.requires.push('../outside.txt');});
    assert.throws(()=>validateBundledLibrary(directory),/Invalid bundled Library path/);
    writeFileSync(path,original);
    writeFileSync(join(directory,'unlisted.tcd'),'not a native project');
    assert.throws(()=>validateBundledLibrary(directory),/Unlisted bundled Library/);
  }finally{rmSync(directory,{recursive:true,force:true});}
});

test('native build entry loads without a pre-existing node_modules directory',()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-clean-build-entry-'));
  try{
    mkdirSync(join(directory,'tools'));
    for(const name of ['build.mjs','native-package.mjs'])copyFileSync(new URL(name,import.meta.url),join(directory,'tools',name));
    const output=execFileSync(process.execPath,[join(directory,'tools/build.mjs'),'--help'],{cwd:directory,encoding:'utf8'});
    assert.match(output,/Usage: .\/build/);
  }finally{rmSync(directory,{recursive:true,force:true});}
});

test('Windows viewer registrations use embedded icons and leave existing defaults alone',()=>{
  const script=readFileSync(new URL('./register-tcd.ps1',import.meta.url),'utf8');
  assert.doesNotMatch(script,/kicad/i);
  const build=readFileSync(new URL('../crates/multicad-app/build.rs',import.meta.url),'utf8');
  for(const {name,extensions,id} of formats){
    const row=script.split(/\r?\n/).find(line=>line.includes(`Id = 'ToskCAD.${name}Preview'`));
    assert(row.includes(`Icon = ${id}; Extensions = @(${extensions.map(ext=>`'.${ext}'`).join(', ')})`));
    assert(build.includes(`.set_icon_with_id("../../assets/branding/app/${name}Icon.ico", "${id}")`));
  }
  const writes=script.split(/\r?\n/).filter(line=>line.includes('SetValue(')&&line.includes('$extension'));
  assert.deepEqual(writes.map(line=>line.trim()),[String.raw`[Microsoft.Win32.Registry]::SetValue("$classes\$extension\OpenWithProgids", $viewer, '')`]);
  assert(script.includes(String.raw`"$classes\$viewer\DefaultIcon", '', ('"{0}",-{1}' -f $executable, $format.Icon)`));
  assert(script.includes(String.raw`"$classes\$viewer\shell\open\command", '', ('"{0}" "%1"' -f $executable)`));
});

test('Linux registers all exchange extensions with their own MIME icons',t=>{
  const stage=mkdtempSync(join(tmpdir(),'toskcad-associations-'));
  t.after(()=>rmSync(stage,{recursive:true,force:true}));
  stageLinuxAssociations(stage);
  const desktop=readFileSync(join(stage,'toskcad.desktop'),'utf8');
  assert.match(desktop,/^Icon=toskcad$/m);
  assert.match(desktop,/^Exec=toskcad %f$/m);
  assert.match(desktop,/^MimeType=application\/x-toskcad-project;application\/x-multicad-project;image\/vnd\.dxf;model\/step;model\/3mf;model\/obj;$/m);
  const mime=readFileSync(join(stage,'share/mime/packages/toskcad.xml'),'utf8');
  assert.doesNotMatch(mime,/kicad/i);
  assert.match(mime,/<glob pattern="\*\.multicad" case-sensitive="false"\/>/);
  assert.deepEqual(readFileSync(join(stage,'share/icons/hicolor/512x512/apps/toskcad.png')),asset('toskcad.png'));
  const project={name:'Project',mime:'application/x-toskcad-project',extensions:['tcd']};
  for(const type of [project,...formats]){
    const icon=type===project?'application-x-toskcad-project':'toskcad-'+type.extensions[0];
    const record=mime.split(`<mime-type type="${type.mime}">`)[1].split('</mime-type>')[0];
    assert(record.includes(`<icon name="${icon}"/>`));
    for(const extension of type.extensions)assert(record.includes(`<glob pattern="*.${extension}" case-sensitive="false"/>`));
    assert.deepEqual(readFileSync(join(stage,`share/icons/hicolor/512x512/mimetypes/${icon}.png`)),asset(type.name+'Icon.png'));
  }
});

test('native development layout preserves executable, bundle identity and notices',()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-layout-'));
  try{
    const binary=executableFixture(directory),original=readFileSync(binary);
    const stage=join(directory,'stage');const layout=assembleRuntime(stage,binary,'1.2.3-dev');
    assert.deepEqual(readFileSync(binary),original,'Packaging must never sign or modify the compiler output');
    if(process.platform!=='darwin')assert.deepEqual(readFileSync(runtimeExecutable(stage)),original);
    assert(!existsSync(join(layout.resources,'native-dependencies.json')));
    if(process.platform==='darwin'){
      const libraries=auditRuntime(layout.executable);
      assert(libraries.length>0,'inspect the actual signed Mach-O fixture');
      assert(libraries.every(library=>!/(?:lib)?TKernel|OpenCascade|OCCT/i.test(library)));
    }
    const iconName=process.platform==='darwin'?'AppIcon.icns':process.platform==='win32'?'AppIcon.ico':'AppIcon.png';
    assert.deepEqual(readFileSync(join(layout.resources,iconName)),readFileSync(new URL(`../assets/branding/app/${iconName}`,import.meta.url)));
    if(process.platform==='linux')assert(existsSync(join(stage,'toskcad.desktop')));
    if(process.platform==='win32'){
      assert.deepEqual(readFileSync(join(stage,'register-tcd.ps1')),readFileSync(new URL('./register-tcd.ps1',import.meta.url)));
      assert.match(readFileSync(join(stage,'README.txt'),'utf8'),/register-tcd\.ps1/);
      const old=join(directory,'old');
      stageLegacyUpdate(stage,old);
      assert(!existsSync(join(old,'register-tcd.ps1')));
      assert.doesNotMatch(readFileSync(join(old,'README.txt'),'utf8'),/register-tcd\.ps1/);
    }
    assert(!existsSync(join(layout.resources,'OCCT-LGPL-EXCEPTION.txt')));
    const cantarell=readFileSync(join(layout.resources,'third-party/bundled-fonts/Cantarell-Regular.txt'),'utf8');
    assert.match(cantarell,/SIL OPEN FONT LICENSE Version 1\.1/);
    assert.match(cantarell,/Jakub Steiner/);
    const readme=readFileSync(join(stage,'README.txt'),'utf8');
    assert.match(readme,/constrained sketches and initial native solid extrusion/);
    assert.match(readme,/Native \.tcd projects support save\/open/);
    assert.match(readme,/DRAWING\.dxf to preview a drawing read-only/);
    assert.match(readme,/existing \.multicad projects still open and save in place/);
    assert.match(readme,/workflows remain under development/);
    assert.match(readme,/toskcad --mcp serves a local MCP client over stdin\/stdout; it opens no network port/);
    assert.doesNotMatch(readme,/project format.*not implemented|CAD workspaces.*not implemented|unsigned native development host/);
    // Every listed demo ships byte-identical, with its manifest, in the
    // platform's resources folder; nothing else from examples/ is copied.
    const examples=join(layout.resources,'examples');
    const manifest=JSON.parse(readFileSync(new URL('../examples/examples.json',import.meta.url),'utf8'));
    const shipped=['examples.json',...new Set(manifest.examples.flatMap(e=>[e.file,...(e.requires??[])]))];
    assert.deepEqual(readdirSync(examples).sort(),[...new Set(shipped.map(f=>f.split('/')[0]))].sort());
    for(const name of shipped)assert.deepEqual(readFileSync(join(examples,...name.split('/'))),readFileSync(new URL(`../examples/${name}`,import.meta.url)),name);
    const hardware=validateBundledLibrary();
    assert.equal(hardware.projects.length,183);
    for(const name of hardware.files)assert.deepEqual(readFileSync(join(layout.resources,'library',...name.split('/'))),readFileSync(new URL(`../library/${name}`,import.meta.url)),name);
    if(process.platform==='darwin')assert.equal(layout.resources,join(stage,'ToskCAD.app/Contents/Resources'));
    else assert.equal(layout.resources,join(stage,'resources'));
    assert.match(readme,/Bundled examples \(Examples, or the welcome screen with no recent projects\): 2 m cabinet with doors, drawers and System 32 shelves, Workbench with a welded frame, C-channel front panel, Adjustable drill guide, Linden House and Workshop, Pantry shelves, Kitchen base, Dining table, Reading table, Sofa, Window seat, Bed, Wardrobe, Vanity, Mirror, Linen cabinet, Towel rail, Toolcase, Linked motion mechanisms, Bookcase with heavy books, Screw shear, Weld load, Wall plug\./);
    assert.match(readme,/editable copy in Documents\/ToskCAD Examples/);
    if(process.platform!=='win32')assert(statSync(layout.executable).mode&0o111);
  }finally{rmSync(directory,{recursive:true,force:true});}
});
test('macOS development bundle declares its principal class and seals every resource',{skip:process.platform!=='darwin'},()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-macos-seal-'));
  try{
    const stage=join(directory,'stage'),layout=assembleRuntime(stage,executableFixture(directory),'1.2.3-dev');
    const bundle=join(stage,'ToskCAD.app');
    const alias=join(bundle,'Contents/MacOS/multicad');
    execFileSync(alias,['--version']);
    const legacy=stageLegacyUpdate(stage,join(directory,'old'));
    assert(legacy.endsWith('/MultiCAD.app/Contents/MacOS/multicad'));
    execFileSync(legacy);
    execFileSync('codesign',['--verify','--deep','--strict',join(directory,'old/MultiCAD.app')]);
    const plist=join(bundle,'Contents/Info.plist');
    assert.equal(execFileSync('plutil',['-extract','NSPrincipalClass','raw','-o','-',plist],{encoding:'utf8'}).trim(),'NSApplication');
    assert.equal(execFileSync('plutil',['-extract','CFBundleIconFile','raw','-o','-',plist],{encoding:'utf8'}).trim(),'AppIcon.icns');
    assert.equal(execFileSync('plutil',['-extract','CFBundleShortVersionString','raw','-o','-',plist],{encoding:'utf8'}).trim(),'1.2.3');
    // Document types: .tcd is the current ToskCAD project; .multicad stays openable.
    const info=JSON.parse(execFileSync('plutil',['-convert','json','-o','-',plist],{encoding:'utf8'}));
    assert.equal(info.CFBundleIdentifier,'de.tokenet.toskcad');
    assert.equal(info.CFBundleName,'ToskCAD');
    assert.equal(info.CFBundleDisplayName,'ToskCAD');
    assert.equal(info.CFBundleExecutable,'toskcad');
    const exported=Object.fromEntries(info.UTExportedTypeDeclarations.map(type=>[type.UTTypeIdentifier,type]));
    assert.deepEqual(exported['de.tokenet.toskcad.project'].UTTypeTagSpecification['public.filename-extension'],['tcd']);
    assert.deepEqual(exported['de.tokenet.multicad.project'].UTTypeTagSpecification['public.filename-extension'],['multicad']);
    assert.equal(exported['de.tokenet.toskcad.project'].UTTypeDescription,'ToskCAD Project');
    assert.equal(exported['de.tokenet.toskcad.project'].UTTypeIconFile,'ProjectIcon.icns');
    assert.equal(exported['de.tokenet.multicad.project'].UTTypeIconFile,'AppIcon.icns');
    for(const doc of info.CFBundleDocumentTypes.filter(doc=>doc.CFBundleTypeRole==='Editor')){
      assert.equal(doc.CFBundleTypeIconFile,exported[doc.LSItemContentTypes[0]].UTTypeIconFile);
    }
    assert.deepEqual(readFileSync(join(layout.resources,'ProjectIcon.icns')),asset('ProjectIcon.icns'));
    for(const type of Object.values(exported))assert(type.UTTypeConformsTo.includes('public.data'));
    const imported=info.UTImportedTypeDeclarations;
    assert.doesNotMatch(JSON.stringify(info),/kicad/i);
    assert.equal(imported.length,3);
    for(const {name,uti,mime,extensions,compatible} of formats){
      assert(!exported[uti]);
      const type=imported.find(t=>t.UTTypeIdentifier===uti);
      if(name==='Obj')assert.equal(type,undefined);
      else{
        assert.deepEqual(type.UTTypeTagSpecification['public.filename-extension'],extensions);
        assert.deepEqual(type.UTTypeTagSpecification['public.mime-type'],[mime]);
        assert.equal(type.UTTypeIconFile,name+'Icon.icns');
      }
      const doc=info.CFBundleDocumentTypes.find(d=>d.LSItemContentTypes.includes(uti));
      assert.equal(doc.CFBundleTypeIconFile,name+'Icon.icns');
      if(compatible)assert(doc.LSItemContentTypes.includes(compatible));
      assert.deepEqual(readFileSync(join(layout.resources,doc.CFBundleTypeIconFile)),asset(doc.CFBundleTypeIconFile));
    }
    assert.deepEqual(info.CFBundleDocumentTypes.map(type=>[type.LSItemContentTypes[0],type.CFBundleTypeRole,type.LSHandlerRank]),
      [['de.tokenet.toskcad.project','Editor','Owner'],['de.tokenet.multicad.project','Editor','Owner'],...formats.map(type=>[type.uti,'Viewer','Alternate'])]);
    execFileSync('plutil',['-lint',plist]);
    execFileSync('codesign',['--verify','--deep','--strict',bundle]);
    const signature=spawnSync('codesign',['--display','--verbose=2',bundle],{encoding:'utf8'});
    assert.equal(signature.status,0,signature.stderr);
    assert.match(signature.stderr,/Signature=adhoc/);
    // Notice collection changes Resources after development assembly. It must
    // reseal the final closure before release packaging, using the same policy.
    const vendor=join(directory,'vendor-fixture');mkdirSync(vendor);
    writeFileSync(join(vendor,'LICENSE'),'Third-party notice fixture');
    collectNotices(layout.resources,directory,{packages:[{source:'registry+https://example.invalid',name:'notice-fixture',version:'1.0.0',license:'MIT',manifest_path:join(vendor,'Cargo.toml')}]});
    assert.deepEqual(JSON.parse(readFileSync(join(layout.resources,'third-party.json'),'utf8')),[{name:'notice-fixture',version:'1.0.0',license:'MIT',source:'registry+https://example.invalid'}]);
    assert.equal(readFileSync(join(layout.resources,'third-party/notice-fixture-1.0.0/LICENSE'),'utf8'),'Third-party notice fixture');
    execFileSync('codesign',['--verify','--deep','--strict',bundle]);
    writeFileSync(join(layout.resources,'LICENSE'),'tampered resource');
    assert.throws(()=>execFileSync('codesign',['--verify','--deep','--strict',bundle],{stdio:'pipe'}));
    assert.match(readFileSync(join(stage,'README.txt'),'utf8'),/macOS bundle is ad-hoc signed/);
  }finally{rmSync(directory,{recursive:true,force:true});}
});
test('notices include font licence sidecars used by sketch text',()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-font-notice-'));
  try{
    for(const name of ['Hack-Regular.ttf','Hack-Regular.txt','UFL.txt','OFL.txt','readme.txt','lib.rs'])writeFileSync(join(directory,name),name);
    assert.equal(isNoticeFile(join(directory,'Hack-Regular.txt')),true);
    assert.equal(isNoticeFile(join(directory,'UFL.txt')),true);
    assert.equal(isNoticeFile(join(directory,'OFL.txt')),true);
    assert.equal(isNoticeFile(join(directory,'readme.txt')),false);
    assert.equal(isNoticeFile(join(directory,'Hack-Regular.ttf')),false);
  }finally{rmSync(directory,{recursive:true,force:true});}
});
test('Windows image verification rejects a console image, missing icon, wrong CPU or developer runtime',()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-pe-contract-'));const file=join(directory,'fixture.exe');
  try{
    writeFileSync(file,windowsImageFixture({delayed:'D3D12.dll'}));
    verifyWindowsIcon(file);
    assert.deepEqual(peImports(file),['KERNEL32.dll','D3D12.dll']);
    writeFileSync(file,windowsImageFixture({direct:'VCRUNTIME140.dll'}));
    assert.throws(()=>peImports(file),/Unbundled Windows runtime/);
    writeFileSync(file,windowsImageFixture({delayed:'MSVCP140.dll'}));
    assert.throws(()=>peImports(file),/Unbundled Windows runtime/);
    writeFileSync(file,windowsImageFixture({subsystem:3}));
    assert.throws(()=>verifyWindowsIcon(file),/Windows GUI subsystem/);
    assert.throws(()=>peImports(file),/Windows GUI subsystem/);
    writeFileSync(file,windowsImageFixture({machine:0xaa64}));
    assert.throws(()=>verifyWindowsIcon(file),/Windows x64/);
    writeFileSync(file,windowsImageFixture({icon:false}));
    assert.throws(()=>verifyWindowsIcon(file),/icon resource/);
    writeFileSync(file,'invalid');assert.throws(()=>peImports(file));
  }finally{rmSync(directory,{recursive:true,force:true});}
});

// A minimal format-2 container with the given canonical source text.
function container(sourceText,{name='Fixture'}={}){
  const source=Buffer.from(sourceText);
  const manifest=Buffer.from(JSON.stringify({identity:{id:'00000000-0000-4000-8000-000000000001',name},source:{length:source.length,sha256:[...createHash('sha256').update(source).digest()]},required_capabilities:[],payloads:[],caches:[],recovery:null}));
  const header=Buffer.alloc(52);header.write('MCADPRJ\0',0,'latin1');header.writeUInt32LE(2,8);header.writeBigUInt64LE(BigInt(manifest.length),12);
  createHash('sha256').update(manifest).digest().copy(header,20);
  return Buffer.concat([header,manifest,source]);
}
test('package validation lists every shipped demo and refuses missing, unlisted or damaged examples',()=>{
  const shipped=validateExamples();
  assert(shipped.examples.includes('welded-workbench.tcd')&&shipped.examples.includes('front-panel.tcd'));
  for(const project of shipped.projects)assert.equal(project.version,2);
  const directory=mkdtempSync(join(tmpdir(),'multicad-examples-'));
  const manifest=examples=>writeFileSync(join(directory,'examples.json'),JSON.stringify({format:'toskcad.examples',version:1,examples}));
  try{
    writeFileSync(join(directory,'a.tcd'),container('{"name":"A"}'));
    writeFileSync(join(directory,'b.tcd'),container('{"name":"B"}'));
    mkdirSync(join(directory,'library'));writeFileSync(join(directory,'library/rails.tcd'),container('{"name":"Rails"}'));
    manifest([{file:'a.tcd'},{file:'b.tcd',requires:['a.tcd','library/rails.tcd']}]);
    assert.deepEqual(validateExamples(directory).files,['a.tcd','b.tcd','examples.json','library/rails.tcd']);
    manifest([{file:'a.tcd'}]);
    assert.throws(()=>validateExamples(directory),/Add b\.tcd to examples\/examples\.json/);
    manifest([{file:'a.tcd'},{file:'b.tcd'},{file:'c.tcd'}]);
    assert.throws(()=>validateExamples(directory),/c\.tcd is listed .* but missing/);
    manifest([{file:'a.tcd'},{file:'b.tcd',requires:['../outside.tcd']}]);
    assert.throws(()=>validateExamples(directory),/not a relative path/);
    manifest([{file:'a.tcd'},{file:'b.tcd',requires:['library/gone.tcd']}]);
    assert.throws(()=>validateExamples(directory),/requires library\/gone\.tcd, which is missing/);
    manifest([{file:'a.tcd'},{file:'b.tcd'}]);
    const good=readFileSync(join(directory,'a.tcd'));
    const damaged=Buffer.from(good);damaged[damaged.length-2]^=1;writeFileSync(join(directory,'a.tcd'),damaged);
    assert.throws(()=>validateExamples(directory),/a\.tcd: canonical source checksum mismatch/);
    writeFileSync(join(directory,'a.tcd'),good.subarray(0,good.length-3));
    assert.throws(()=>validateExamples(directory),/truncated/);
    writeFileSync(join(directory,'a.tcd'),Buffer.concat([good,Buffer.from('x')]));
    assert.throws(()=>validateExamples(directory),/trailing data/);
    writeFileSync(join(directory,'a.tcd'),'{"not":"native"}');
    assert.throws(()=>validateExamples(directory),/not a native ToskCAD project/);
    writeFileSync(join(directory,'a.tcd'),container('{"path":"/Users/someone/cad/rail.tcd"}'));
    assert.throws(()=>checkProjectContainer(join(directory,'a.tcd')),/absolute developer path/);
    writeFileSync(join(directory,'a.tcd'),good);
    writeFileSync(join(directory,'examples.json'),'{');
    assert.throws(()=>validateExamples(directory),/not JSON/);
    rmSync(join(directory,'examples.json'));
    assert.throws(()=>validateExamples(directory),/Missing .*examples\.json/);
  }finally{rmSync(directory,{recursive:true,force:true});}
});

// A stand-in stdio server (not ToskCAD) exercises the client side of the
// packaged MCP smoke: protocol order, backend identity and STEP closure.
function fakeMcpServer(directory,{backend='rust',step='ISO-10303-21;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n',exitCode=0,parts=[{part:'p1',volume_mm3:12}]}={}){
  const script=join(directory,'fake-mcp.mjs');
  writeFileSync(script,`import {createInterface} from 'node:readline';import {writeFileSync} from 'node:fs';import {join} from 'node:path';
const args=process.argv.slice(2);const exportDir=args[args.indexOf('--export-dir')+1];
if(args[0]!=='--mcp'||!args.includes('--project'))process.exit(9);
const reply=(id,result)=>process.stdout.write(JSON.stringify({jsonrpc:'2.0',id,result})+'\\n');
const tool=(id,value)=>reply(id,{content:[{type:'text',text:JSON.stringify(value)}],structuredContent:value});
createInterface({input:process.stdin}).on('line',line=>{const m=JSON.parse(line);
  if(m.method==='initialize')reply(m.id,{serverInfo:{name:'toskcad'},capabilities:{tools:{}}});
  else if(m.method==='tools/call'){const n=m.params.name;
    if(n==='document_info')tool(m.id,{geometry_backend:${JSON.stringify(backend)},project_path:process.argv[process.argv.indexOf('--project')+1],revision:0,name:'Front panel'});
    else if(n==='evaluate_model')tool(m.id,{parts:${JSON.stringify(parts)}});
    else if(n==='export_step'){writeFileSync(join(exportDir,m.params.arguments.file_name),${JSON.stringify(step)});tool(m.id,{written:true});}}
}).on('close',()=>process.exit(${exitCode}));
`);
  return (executable,args,options)=>spawn(process.execPath,[script,...args],options);
}
test('packaged MCP smoke opens a project, requires the Rust backend and a complete STEP export',async()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-mcp-smoke-'));
  try{
    const project=join(directory,'front-panel.tcd');writeFileSync(project,'');
    const options=extra=>({project,exportDirectory:join(directory,'export'),timeoutMs:30000,...extra});
    const summary=await mcpSmoke('toskcad',options({spawnProcess:fakeMcpServer(directory)}));
    assert.deepEqual(summary,{serverName:'toskcad',geometryBackend:'rust',document:'Front panel',parts:1,exported:'p1',stepBytes:46});
    await assert.rejects(mcpSmoke('toskcad',options({spawnProcess:fakeMcpServer(directory,{backend:'opencascade'})})),/geometry backend opencascade/);
    await assert.rejects(mcpSmoke('toskcad',options({spawnProcess:fakeMcpServer(directory,{parts:[{part:'p1',volume_mm3:0}]})})),/no solid part/);
    await assert.rejects(mcpSmoke('toskcad',options({spawnProcess:fakeMcpServer(directory,{step:'ISO-10303-21;\nDATA;\n'})})),/complete ISO 10303-21/);
    await assert.rejects(mcpSmoke('toskcad',options({spawnProcess:fakeMcpServer(directory,{exitCode:3})})),/exited with 3/);
  }finally{rmSync(directory,{recursive:true,force:true});}
});
test('the packaged MCP smoke opens a listed bundled example',()=>{
  assert(validateExamples().examples.includes(MCP_SMOKE_EXAMPLE));
  assert.equal(bundledExamplePath('/r'),join('/r','examples',MCP_SMOKE_EXAMPLE));
});

test('source packaging extracts the requested commit and removes the tar on success and failure',()=>{
  const directory=mkdtempSync(join(tmpdir(),'multicad-source-'));
  try{
    const source=join(directory,'source');
    const commit=execFileSync('git',['rev-parse','HEAD'],{encoding:'utf8'}).trim();
    extractSourceCommit(source,commit);
    assert.deepEqual(readFileSync(join(source,'website/manual.html')),
      execFileSync('git',['show',commit+':website/manual.html'],{maxBuffer:8*1024*1024}));
    assert.deepEqual(readdirSync(directory),['source']);
    assert.throws(()=>extractSourceCommit(source,'invalid:revision:for:test'));
    assert.deepEqual(readdirSync(directory),['source']);
  }finally{
    rmSync(directory,{recursive:true,force:true});
  }
});
