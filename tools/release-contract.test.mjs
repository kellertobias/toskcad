import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { githubRepositoryUrl, requirePublicationEnvironment, requireVersion } from './release-policy.mjs';
import {archiveName,archiveRunArguments,archiveTargetDirectory,archiveWorkspace,prepareArchiveRun,exampleGeneratorFilter,nextestVersion,packageTestArguments,partitionArgument,testPartitions,workspaceArchiveArguments,workspaceDocTestArguments,workspaceTestArguments} from './native-test-shard.mjs';

const require = createRequire(import.meta.url);
const config = require('../release.config.cjs');
const git = (cwd, args) => execFileSync('git', args, {cwd, encoding:'utf8', stdio:['ignore','pipe','pipe']}).trim();
function preview(sourceRoot) {
  // semantic-release hooks stdout; isolate it from node:test's worker protocol.
  const environment={...process.env};delete environment.NODE_TEST_CONTEXT;
  // The fixture is its own repository on main. Hide the runner's CI identity
  // so a test run on a feature branch does not read that branch as the target.
  for(const key of Object.keys(environment))if(key==='CI'||key.startsWith('GITHUB_'))delete environment[key];
  const program=`import { Writable } from 'node:stream';
    import { runRelease } from ${JSON.stringify(new URL('./run-semantic-release.mjs',import.meta.url).href)};
    const sink=new Writable({write(_chunk,_encoding,done){done();}});
    const result=await runRelease({dryRun:true,sourceRoot:process.argv[1],stdout:sink,stderr:sink});
    console.log(JSON.stringify(result===false?{version:null}:{version:result.nextRelease.version,notes:result.nextRelease.notes}));`;
  return JSON.parse(execFileSync(process.execPath,['--input-type=module','--eval',program,sourceRoot],{encoding:'utf8',env:environment}));
}

function fixture(message, initial = false) {
  const dir = mkdtempSync(join(tmpdir(),'multicad-release-contract-'));
  git(dir,['init','-b','main']);
  git(dir,['config','user.name','Release test']);git(dir,['config','user.email','test@example.invalid']);
  writeFileSync(join(dir,'Cargo.toml'),'[workspace.package]\nversion = "0.1.0-dev"\n');
  // A clone has no installed dependencies: preview must bypass its config.
  writeFileSync(join(dir,'release.config.cjs'),"require('multicad-deliberately-uninstalled-fixture');\n");
  git(dir,['add','Cargo.toml','release.config.cjs']);git(dir,['commit','-m','chore: initial fixture']);
  if(!initial)git(dir,['tag','v1.2.3']);
  git(dir,['commit','--allow-empty','-m',message]);
  return dir;
}

for(const [message,expected,initial] of [
  ['fix: repair a reference','1.2.4',false],
  ['perf: improve picking','1.2.4',false],
  ['feat: add a sketch','1.3.0',false],
  ['feat!: replace project format','2.0.0',false],
  ['ci: configure runners',null,false],
  ['feat: first native feature','0.1.0',true],
  ['fix: first reference repair','0.0.1',true],
])test(`actual release-engine preview: ${message}`,async()=>{
  const dir=fixture(message,initial);
  try{
    const before=git(dir,['show-ref']);
    const result=preview(dir);
    assert.equal(result.version,expected);
    assert.equal(git(dir,['show-ref']),before,'preview must not mutate source refs');
    assert.equal(git(dir,['status','--porcelain']),'');
    assert.equal(git(dir,['remote','-v']),'');
    if(result.version)assert.match(result.notes,/sketch|reference|picking|format|feature/i);
  }finally{rmSync(dir,{recursive:true,force:true});}
});

test('an already tagged commit is a no-op on retry',async()=>{
  const dir=fixture('fix: released change');
  try{
    git(dir,['tag','v1.2.4']);const refs=git(dir,['show-ref']);
    assert.equal(preview(dir).version,null);
    assert.equal(git(dir,['show-ref']),refs);
  }finally{rmSync(dir,{recursive:true,force:true});}
});

test('tag-only configuration has no npm or release-commit plugin',()=>{
  assert.deepEqual(config.branches,['main']);assert.equal(config.tagFormat,'v${version}');
  const plugins=config.plugins.map(p=>Array.isArray(p)?p[0]:p);
  assert(!plugins.some(p=>/semantic-release[/\\](?:git|npm)[/\\]/u.test(p)));
  const githubPlugin=require.resolve('@semantic-release/github');
  assert(plugins.includes(githubPlugin));
  const provider=config.plugins.find(p=>Array.isArray(p)&&p[0]===githubPlugin)[1];
  assert.equal(provider.successComment,false);assert.equal(provider.failComment,false);
  assert(provider.assets.includes('artifacts/release/*-windows-x64.exe'));
  assert(provider.assets.includes('artifacts/release/*.sha256'));
});

test('publication is disabled unless every trusted activation condition is present',()=>{
  const env={GITHUB_ACTIONS:'true',GITHUB_EVENT_NAME:'push',GITHUB_REF:'refs/heads/main',GITHUB_REPOSITORY:'example/application',GITHUB_SHA:'a'.repeat(40),MULTICAD_EXPECTED_RELEASE_VERSION:'1.2.3',MULTICAD_RELEASES_ENABLED:'true',GITHUB_TOKEN:'test-only'};
  assert.doesNotThrow(()=>requirePublicationEnvironment(env));
  for(const key of Object.keys(env)){const copy={...env};delete copy[key];assert.throws(()=>requirePublicationEnvironment(copy),undefined,key);}
  assert.throws(()=>requirePublicationEnvironment({...env,GITHUB_EVENT_NAME:'pull_request'}));
  assert.throws(()=>requirePublicationEnvironment({...env,GITHUB_REF:'refs/tags/v1.2.3'}));
  assert.throws(()=>githubRepositoryUrl({...env,GITHUB_SERVER_URL:'https://forgejo.example.invalid'}));
});

test('version and repository inputs cannot escape their intended scope',()=>{
  for(const value of ['v1.2.3','1.2','1.2.3\nrelease=true','../1.2.3'])assert.throws(()=>requireVersion(value));
  for(const repository of ['owner/repo/extra','../repo','https://example.invalid/repo'])assert.throws(()=>githubRepositoryUrl({GITHUB_REPOSITORY:repository}));
  assert.equal(githubRepositoryUrl({GITHUB_REPOSITORY:'owner/repo'}),'https://github.com/owner/repo.git');
});

test('Windows portable smoke uses bounded retries to remove its scratch directory',()=>{
  const portable=readFileSync(new URL('./windows-portable.mjs',import.meta.url),'utf8');
  assert.match(portable,/finally\s*\{[^}]*rmSync\(scratch,\{recursive:true,force:true,maxRetries:10,retryDelay:200\}\)/);
});

test('native regression suites are read-only and stay runnable by hand',()=>{
  const regression=readFileSync(new URL('../.github/workflows/native-regression.yml',import.meta.url),'utf8');
  const release=readFileSync(new URL('../.github/workflows/release.yml',import.meta.url),'utf8');
  const owned=readFileSync(new URL('../.github/workflows/owned-kernel.yml',import.meta.url),'utf8');
  assert.match(regression,/^permissions:\n {2}contents: read$/m);
  assert.doesNotMatch(regression,/secrets\.|: *write|npm publish|semantic-release|git push|git tag/);
  assert.match(regression,/^ {2}workflow_dispatch:$/m);
  for(const os of ['ubuntu-24\\.04','macos-15','windows-2025'])assert.match(regression,new RegExp(`- os: ${os}\\n`));
  // Named suites are modules of each crate's merged integration binary.
  for(const suite of ['--bin multicad files::','test(/^release_hardening::/)','test(/^project_file::/)','drawing_exports|','|control_desk)::/)','cargo nextest run --workspace --locked --no-fail-fast'])assert(regression.includes(suite),suite);
  assert.doesNotMatch(regression,/--test (release_hardening|project_file|runtime|worker|drawing_exports|makerspace|mcp|cli)\b/);
  assert.doesNotMatch(regression,/cargo test /);
  for(const os of ['ubuntu-24\\.04','macos-15','windows-2025'])for(const group of ['kernel','files','interface'])assert.match(regression,new RegExp(`- os: ${os}\\n.*\\n {12}group: ${group}\\n`),`${os} ${group}`);
  // The partitioned complete-workspace archive runs every test these named
  // suites run, so publication no longer waits for a second compile of them.
  assert.doesNotMatch(release,/native-regression\.yml/);
  const packaging=readFileSync(new URL('./package-release.mjs',import.meta.url),'utf8');
  assert.match(packaging,/const testArgs=packageTestArguments\(process\.env\.MULTICAD_PACKAGE_TESTS\?\?'full'\)/);
  assert.match(packaging,/if\(testArgs\)\{\n    run\('cargo',testArgs,\{env,stdio:'inherit'\}\);\n    run\('cargo',workspaceDocTestArguments\(\),\{env,stdio:'inherit'\}\);\n  \}/);
  assert.deepEqual(workspaceDocTestArguments(),['test','--workspace','--doc','--profile','ci','--locked']);
  // Every platform package job runs the packaged example/MCP workflow and the
  // statically linked OpenCascade code audit on the archived executable.
  assert.match(packaging,/rejectOCCTLibraries\(runtimeLibraries\);\n    checkStaticCode\(readFileSync\(layout\.executable\)\);/);
  assert.match(packaging,/await mcpSmoke\(layout\.executable,/);
  assert.match(packaging,/await smokePortable\(file,\{version,commit,validateDiagnostics\}\);/);
  const install=`- name: Install pinned cargo-nextest\n        run: cargo install cargo-nextest --version ${nextestVersion} --locked\n`;
  assert.equal(regression.split(install).length-1,1);
  // CI downloads the same pinned nextest release instead of compiling it.
  const bootstrap=readFileSync(new URL('../.github/actions/install-cargo-nextest/action.yml',import.meta.url),'utf8');
  assert.equal(release.split('uses: ./.github/actions/install-cargo-nextest').length-1,2);
  assert(bootstrap.includes(`tool: nextest@${nextestVersion}`));
  assert(bootstrap.includes(`$version = '${nextestVersion}'`));
  assert.match(bootstrap,/if: runner\.os != 'Windows'\n      uses: taiki-e\/install-action@cfdb7ed4ccc7c7dce37759eae89dc5674b469b39/);
  assert.match(bootstrap,/if: runner\.os == 'Windows'\n      shell: pwsh/);
  assert.match(bootstrap,/Get-FileHash -LiteralPath \$archive -Algorithm SHA256[\s\S]*Expand-Archive -LiteralPath \$archive/);
  assert.match(bootstrap,/\$sha256 = '[0-9a-f]{64}'/);
  assert.match(bootstrap,/& \$executable nextest --version/);
  assert.match(bootstrap,/\$reportedVersion\[0\] -notmatch \$pattern/);
  assert.doesNotMatch(bootstrap,/\bunzip\b|cargo-binstall/);
  assert.doesNotMatch(release,/cargo install cargo-nextest/);
  const cargo=readFileSync(new URL('../Cargo.toml',import.meta.url),'utf8');
  const profile=cargo.split('[profile.ci]')[1]?.split(/\n\[/)[0];
  assert(profile,'An optimized CI test profile must exist');
  assert.match(profile,/inherits = "dev"/);
  assert.match(profile,/opt-level = 2/);
  assert.match(profile,/debug-assertions = true/);
  assert.match(profile,/overflow-checks = true/);
  assert.match(owned,/^permissions:\n {2}contents: read$/m);
  assert.match(owned,/os: \[ubuntu-24\.04, ubuntu-24\.04-arm, macos-15, windows-2025\]/);
  assert(owned.includes('cargo test -p multicad-precision -p multicad-rust-kernel --profile ci --locked'));
  assert(owned.includes('cargo clippy -p multicad-precision -p multicad-rust-kernel --all-targets --profile ci --locked -- -D warnings'));
  for(const workflow of [owned,regression,release])assert.doesNotMatch(workflow,/foundation-deps|spikes\/native-foundation|native-deps|features.*occt|MULTICAD_OCCT/);
  assert.match(release,/uses: \.\/\.github\/workflows\/owned-kernel\.yml/);
  // Dependency caches only restore compiled dependencies; every job still
  // checks out and builds the exact commit.
  const cache='uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3';
  assert.equal(release.split(cache).length-1,3);
  assert.equal(owned.split(cache).length-1,1);
});

test('active build instructions do not direct developers to the retired provider',()=>{
  for(const file of ['README.md','docs/BUILDING.md','docs/RELEASING.md']){
    const text=readFileSync(new URL('../'+file,import.meta.url),'utf8');
    assert.doesNotMatch(text,/foundation-deps|native-dependencies\.json|target\/native|spikes\/native-foundation|OCCT is statically linked|with exact Open CASCADE/);
    assert.match(text,/Rust/);
  }
});

test('every platform compiles the workspace tests once and its archive runs all gate publication',()=>{
  const release=readFileSync(new URL('../.github/workflows/release.yml',import.meta.url),'utf8');
  const base=['nextest','run','--workspace','--cargo-profile','ci','--locked','--no-fail-fast'];
  assert.deepEqual(workspaceTestArguments(),base);
  assert.deepEqual(workspaceTestArguments('generators'),[...base,'-E',`test(${exampleGeneratorFilter})`]);
  assert.deepEqual(workspaceTestArguments('remaining'),[...base,'-E',`not test(${exampleGeneratorFilter})`]);
  assert.throws(()=>workspaceTestArguments('typo'));
  // One archive holds every workspace test binary; each runner runs one
  // count partition of it, so the runners together run every test once.
  assert.deepEqual(workspaceArchiveArguments('a.tar.zst'),['nextest','archive','--workspace','--cargo-profile','ci','--locked','--archive-file','a.tar.zst']);
  assert.equal(archiveName,'nextest.tar.zst');
  assert(Number.isInteger(testPartitions)&&testPartitions>1);
  for(let k=1;k<=testPartitions;k++){
    assert.equal(partitionArgument(k),`count:${k}/${testPartitions}`);
    assert.deepEqual(archiveRunArguments('a.tar.zst',k),['nextest','run','--archive-file','a.tar.zst','--workspace-remap','.','--extract-to','.','--extract-overwrite','--no-fail-fast','--partition',`count:${k}/${testPartitions}`]);
  }
  for(const bad of [0,testPartitions+1,1.5,undefined,Number.NaN])assert.throws(()=>archiveRunArguments('a.tar.zst',bad),/Invalid test partition/);
  // Local packaging tests first; the CI package job leaves that to the
  // archive runs of the same commit.
  assert.deepEqual(packageTestArguments('full'),base);
  assert.equal(packageTestArguments('gated'),null);
  assert.throws(()=>packageTestArguments('remaining'));
  assert.equal(release.match(/MULTICAD_PACKAGE_TESTS/g)?.length,1);
  assert.match(release,/ {6}MULTICAD_PACKAGE_TESTS: gated\n/);
  const job=name=>release.split(`\n  ${name}:\n`)[1]?.split(/\n  [a-z_]+:\n/)[0]??'';
  const archive=job('test_archive'),test=job('test'),pack=job('package');
  for(const [target,os] of [
    ['linux-x64','ubuntu-24.04'],
    ['linux-arm64','ubuntu-24.04-arm'],
    ['macos-arm64','macos-15'],
    ['windows-x64','windows-2025'],
  ]){
    for(const text of [archive,pack])assert(text.includes(`- os: ${os}\n            target: ${target}\n`));
    assert(test.includes(`- target: ${target}\n            os: ${os}\n`));
  }
  assert(test.includes('target: [linux-x64, linux-arm64, macos-arm64, windows-x64]'));
  assert(archive.includes('run: node tools/native-test-shard.mjs archive nextest'));
  // Tests start `multicad` through a compile-time path; extracted archives
  // put binaries in `target/`, so the archive job compiles exactly there.
  assert(archive.includes('      CARGO_TARGET_DIR: ${{ github.workspace }}/target\n'));
  assert.equal(archiveTargetDirectory('/w'),join('/w','target'));
  // Extracted archives lack CARGO_TARGET_TMPDIR; the runner creates it.
  const workspace=mkdtempSync(join(tmpdir(),'multicad-archive-run-'));
  try{
    const tmp=prepareArchiveRun(workspace);
    assert.equal(tmp,join(workspace,'target','tmp'));
    assert(statSync(tmp).isDirectory());
    assert.equal(prepareArchiveRun(workspace),tmp);
  }finally{rmSync(workspace,{recursive:true,force:true});}
  const saved=process.env.CARGO_TARGET_DIR;
  try{
    for(const wrong of [undefined,'target/cargo']){
      if(wrong===undefined)delete process.env.CARGO_TARGET_DIR;else process.env.CARGO_TARGET_DIR=wrong;
      assert.throws(()=>archiveWorkspace('unused'),/CARGO_TARGET_DIR=/);
    }
  }finally{if(saved===undefined)delete process.env.CARGO_TARGET_DIR;else process.env.CARGO_TARGET_DIR=saved;}
  assert(archive.includes('run: cargo test --workspace --doc --profile ci --locked'));
  assert(archive.includes('run: node tools/release-budgets.mjs --profile ci --repeat 1'));
  assert(archive.includes('name: nextest-${{ matrix.target }}-${{ github.sha }}\n          path: nextest/nextest.tar.zst\n'));
  assert.equal(archive.match(/path: nextest\/[^\n]*\.tar\.zst/g)?.length,1);
  assert.match(test,/needs: test_archive\n/);
  assert(test.includes(`partition: [${Array.from({length:testPartitions},(_,i)=>i+1).join(', ')}]`));
  assert(test.includes('name: nextest-${{ matrix.target }}-${{ github.sha }}\n'));
  assert(test.includes('run: node tools/native-test-shard.mjs shard nextest.tar.zst ${{ matrix.partition }}'));
  assert.doesNotMatch(pack,/nextest/);
  // Packaging runs `tar`; Git Bash's GNU tar misreads Windows drive paths.
  assert.doesNotMatch(pack,/shell: bash/);
  assert.match(release,/needs: \[metadata, quality, package, test, owned-kernel\]/);
});

test('each crate links its integration tests into one test binary',()=>{
  // One executable per test file made CI link about 660 test binaries; each
  // crate now declares its test files as modules of tests/main.rs. A file
  // whose helpers load further modules or crate sources may stay a [[test]]
  // target of its own, and every test binary checks that no file is left out.
  const crates=new URL('../crates/',import.meta.url);
  let checked=0;
  for(const crate of readdirSync(crates)){
    const tests=new URL(`${crate}/tests/`,crates);
    if(!existsSync(tests)||!readdirSync(tests).some(f=>f.endsWith('.rs')))continue;
    const manifest=readFileSync(new URL(`${crate}/Cargo.toml`,crates),'utf8');
    assert.match(manifest,/^autotests = false$/m,crate);
    assert.match(manifest,/\[\[test\]\]\nname = "integration"\npath = "tests\/main\.rs"\n/,crate);
    const main=readFileSync(new URL('main.rs',tests),'utf8');
    assert.match(main,/fn every_test_file_is_built\(\)/,crate);
    const separate=[...manifest.matchAll(/^path = "tests\/([a-z0-9_]+)\.rs"$/gm)].map(m=>m[1]).filter(n=>n!=='main');
    const modules=new Set([...main.matchAll(/^mod ([a-z0-9_]+);$/gm)].map(m=>m[1]));
    for(const file of readdirSync(tests).filter(f=>f.endsWith('.rs')&&f!=='main.rs')){
      const stem=file.slice(0,-3);
      assert(modules.has(stem)!==separate.includes(stem),`${crate}/tests/${file}: a module of main.rs or a [[test]] target, not both`);
    }
    assert(separate.length<=modules.size,`${crate}: most test files share the integration binary`);
    checked++;
  }
  assert(checked>=8,`checked ${checked} crates`);
});

test('hosted release notes stay below GitHub\'s body limit and link the full change list',async()=>{
  const capped=require('./semantic-release-capped-notes.cjs');
  assert(capped.NOTES_LIMIT<capped.GITHUB_RELEASE_BODY_LIMIT);
  const notesPlugin=config.plugins.find(p=>Array.isArray(p)&&String(p[0]).endsWith('semantic-release-capped-notes.cjs'));
  assert(notesPlugin,'release notes must go through the capped generator');
  assert.deepEqual(notesPlugin[1],{preset:'conventionalcommits'});
  const context={env:{GITHUB_REPOSITORY:'owner/repo'},lastRelease:{gitTag:'v0.1.0'},nextRelease:{gitTag:'v0.2.0'}};
  const short='## 0.2.0\n\n* a change\n';
  assert.equal(capped.capNotes(short,context),short);
  const lines=Array.from({length:6000},(_,i)=>`* change ${i} ${'x'.repeat(40)}`);
  const long=`## 0.2.0\n\n${lines.join('\n')}\n`;
  const result=capped.capNotes(long,context);
  assert(result.length<=capped.NOTES_LIMIT,`${result.length}`);
  assert(result.endsWith('Full list of changes: https://github.com/owner/repo/compare/v0.1.0...v0.2.0\n'));
  const body=result.split('\n\n---\n\n')[0];
  assert(long.startsWith(body),'truncation keeps an unmodified prefix');
  assert(lines.includes(body.split('\n').at(-1)),'truncation keeps whole lines');
  assert.equal(capped.capNotes(long,{},1000).length<=1000,true);
});
