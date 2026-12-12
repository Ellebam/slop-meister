"""The page helper reads, fills and closes only this session's tab and the popups it opened."""

import json

import pytest

from slopmeister.session import browser_runtime as runtime
from slopmeister.session import browser_state as state
from tests.support.browser_input import HELPER, node

# Five pages of one profile: a peer's tab, the own tab T1, its popup, the popup's popup, and a
# popup of the peer. A page whose target does not answer belongs to nobody.
PAGES = """
const {route}=require(process.argv[1]);
const request=JSON.parse(process.argv[2]);
const closed=[];
const targets=async()=>({targetInfos:['T0','T1','T2','T3','T4'].filter(id=>!closed.includes(id))
 .map(targetId=>({targetId}))});
const page=(id,opener,url)=>({
 context:()=>({browser:()=>({newBrowserCDPSession:async()=>({send:targets})}),newCDPSession:async()=>({detach:async()=>{},send:async()=>{
  if(!id)throw Error('gone');return {targetInfo:{targetId:id,openerId:opener}}}})}),
 url:()=>url,frames:()=>[],close:async()=>{closed.push(id)}});
const pages=[page('T0',undefined,'https://peer.example/a'),page('T1',undefined,'https://own.example/p'),
 page('T2','T1','https://own.example/popup'),page('T3','T2','https://own.example/deeper'),
 page('T4','T0','https://peer.example/popup'),page(null,'T1','https://own.example/gone')];
route(request.main===false?pages.filter((_,i)=>i!==1):pages,request).then(
 result=>console.log(JSON.stringify({result,closed})),
 error=>console.log(JSON.stringify({error:error.message,closed})));
"""


def run(request):
    done = node("-e", PAGES, str(HELPER), json.dumps(request))
    assert done.returncode == 0, done.stderr
    return json.loads(done.stdout)


def test_a_check_reads_only_the_own_tab_and_the_popups_it_opened():
    found = run({"action": "filled", "own": "T1", "current": 2, "selectors": []})["result"]
    assert found == {
        "result": "EMPTY",
        "pages": 3,
        "address": "https://own.example/p",
        "main": 1,
        "owned": [1, 2, 3],
    }


@pytest.mark.parametrize("current", [0, 4, 5])
def test_a_current_tab_of_another_session_is_named(current):
    found = run({"action": "filled", "own": "T1", "current": current, "selectors": []})
    assert found["result"] == {"result": "FOREIGN"}


@pytest.mark.parametrize(
    ("action", "result"), [("filled", "PAGE_LOST"), ("fill", "BROWSER_BLOCKED")]
)
def test_a_lost_own_tab_reads_and_fills_nothing(action, result):
    request = {"action": action, "own": "T1", "main": False, "current": None, "selectors": []}
    found = run({**request, "steps": [{"origin": "https://own.example", "path": "/p"}]})
    assert found["result"]["result"] == result
    if action == "fill":
        assert found["result"]["credential_input"] is False


def test_close_ends_the_own_popups_before_the_own_tab_and_nothing_else():
    assert run({"action": "close", "own": "T1"})["closed"] == ["T2", "T3", "T1"]


def test_close_is_refused_while_the_browser_still_shows_the_own_tab():
    ended = run({"action": "close", "own": "T1", "main": False})
    assert ended == {"error": "PAGE_OPERATION_FAILED", "closed": ["T2", "T3"]}


@pytest.mark.parametrize("index", [0, 1, 4])
def test_closing_one_tab_reaches_only_an_own_popup(index):
    assert run({"action": "close", "own": "T1", "index": index}) == {
        "error": "PAGE_OPERATION_FAILED",
        "closed": [],
    }
    assert run({"action": "close", "own": "T1", "index": 3})["closed"] == ["T3"]


# One Chrome for the page tool and the helper, with its tabs in a file. P1 and P2 belong to peers.
# MOMENT names what goes wrong with the new tab T1. The helper has run for 12 seconds already.
BROWSER = """
const fs=require('node:fs');
const file=__dirname+'/tabs.json',moment=MOMENT;
const read=()=>JSON.parse(fs.readFileSync(file));
const write=state=>fs.writeFileSync(file,JSON.stringify(state));
const note=(id,found)=>{const state=read();
 Object.assign(state.tabs.find(tab=>tab.id===id)??{},found);write(state)};
const here=id=>read().tabs.some(tab=>tab.id===id);
const gone=id=>{const {tabs,current}=read(),at=tabs.findIndex(tab=>tab.id===id);
 const left=tabs.filter(tab=>tab.id!==id);
 write({tabs:left,current:current===id?left[Math.min(at,left.length-1)]?.id:current})};
const add=()=>{const state=read();state.tabs.push({id:'T1',url:'about:blank'});write(state);
 if(moment==='opened')gone('T1')};
const visit=(url,limit)=>{note('T1',{url,limit});if(moment==='arrived')gone('T1')};
let connected=true;
const reach=()=>{if(!connected)throw Error('no connection')};
const targets=async()=>({targetInfos:read().tabs.map(tab=>({targetId:tab.id}))});
const browser=()=>({newBrowserCDPSession:async()=>{reach();return {send:targets}}});
const made={};
const page=id=>made[id]??={isClosed:()=>!connected||!here(id),frames:()=>[],
 url:()=>read().tabs.find(tab=>tab.id===id).url,
 close:async()=>{if(moment==='stuck')throw Error('stuck');if(connected)gone(id)},
 context:()=>({browser,newCDPSession:async()=>({detach:async()=>{},send:async()=>{
  if(!here(id))throw Error('closed');return {targetInfo:{targetId:id}}}})}),
 setViewportSize:async size=>note(id,{size}),
 waitForLoadState:async(_,{timeout})=>note(id,{load:timeout}),
 goto:async(url,{timeout})=>{connected=moment!=='disconnected';reach();
  if(['unreachable','stuck'].includes(moment))throw Error(`page.goto: net::ERR_FAILED at ${url}`);
  if(moment==='stalled')throw Error(`page.goto: Timeout ${timeout}ms exceeded.\n to "${url}"`);
  if(moment==='slow')process.uptime=()=>48;
  visit(url,timeout)}};
const context={browser,
 pages:()=>read().tabs.map(tab=>page(tab.id)),newPage:async()=>{add();
  if(moment==='refused')throw Error('no new tab');
  if(moment==='created'){gone('T1');throw Error('Page has been closed.')}
  return page('T1')}};
const connect=async()=>{process.uptime=()=>12;return {contexts:()=>[context]}};
module.exports={chromium:{connect},moment,read,write,gone,add,visit};
"""
TOOL = """
const {moment,read,write,gone,add,visit}=require('./library.js');
const [command,value]=process.argv.slice(2).filter(word=>!word.startsWith('-s='));
if(command==='tab-new'){add();if(read().tabs.length>2){write({...read(),current:'T1'});visit(value)}}
if(command==='tab-select'){
 if(moment==='shifted')gone('P1');
 const tab=read().tabs[value];if(!tab)process.exit(1);write({...read(),current:tab.id})}
const {tabs,current}=read();
if(command==='tab-list')tabs.forEach(({id,url},i)=>
 console.log(`- ${i}:${id===current?' (current)':''} [](${url})`));
const open='  - status: open\\n  - browser-type: chrome';
if(command==='list')console.log(`- keep:\\n${open}\\n- job:\\n${open} (attached)`);
"""
PEERS = [{"id": name, "url": f"https://peer.example/{name}"} for name in ("P1", "P2")]


@pytest.fixture
def start(tmp_path, monkeypatch):
    """Start a session beside two peers, through the real helper. Gives the result and the tabs."""
    for module in (runtime, state):
        monkeypatch.setattr(module, "TEMP_ROOT", tmp_path)
    monkeypatch.setattr(state, "PROFILES", tmp_path / "profiles")
    monkeypatch.setattr(state, "RUNTIME", tmp_path / "run")
    monkeypatch.setattr(state, "OPERATOR_PROFILE", {})
    monkeypatch.setattr(state.sys, "platform", "linux")
    monkeypatch.setattr(runtime, "PAGE_ENTRY", tmp_path / "tool.js")
    monkeypatch.setattr(runtime, "LIBRARY", tmp_path / "library.js")
    monkeypatch.setattr(runtime, "socket", lambda _root: "unused")

    def run(moment):
        (tmp_path / "library.js").write_text(BROWSER.replace("MOMENT", json.dumps(moment)))
        (tmp_path / "tool.js").write_text(TOOL)
        (tmp_path / "tabs.json").write_text(json.dumps({"tabs": PEERS, "current": "P1"}))
        try:
            result = runtime.start("https://own.example/p?user=net::ERR_X", "test")
        except ValueError as error:
            result = str(error)
        return result, json.loads((tmp_path / "tabs.json").read_text())["tabs"]

    return run


@pytest.mark.parametrize(("moment", "load"), [("never", 5000), ("slow", 2000)])
def test_start_owns_the_tab_it_opened_and_leaves_time_to_close_it(start, moment, load):
    result, tabs = start(moment)
    assert result["url"] == "https://own.example/p"
    size = {"width": 1280, "height": 800}
    url = "https://own.example/p?user=net::ERR_X"
    own = {"id": "T1", "url": url, "limit": 38000, "load": load, "size": size}
    assert tabs == [*PEERS, own]


@pytest.mark.parametrize(
    ("moment", "reason", "left"),
    [
        ("created", "BROWSER_START_FAILED: " + runtime.TAB_LOST, PEERS),
        ("opened", "BROWSER_START_FAILED: " + runtime.TAB_LOST, PEERS),
        ("arrived", "BROWSER_START_FAILED: " + runtime.TAB_LOST, PEERS),
        ("stalled", "BROWSER_START_FAILED: the page did not load", PEERS),
        ("unreachable", "BROWSER_START_FAILED: net::ERR_FAILED", PEERS),
        ("shifted", "BROWSER_PAGE_NOT_REACHED: " + runtime.FOREIGN, PEERS[1:]),
    ],
)
def test_a_start_that_loses_its_new_tab_fails_and_takes_no_other_tab(
    start, tmp_path, moment, reason, left
):
    result, tabs = start(moment)
    assert result == f"{reason}; the state is closed"
    assert tabs == left and not list(tmp_path.glob(state.PREFIX + "*"))


@pytest.mark.parametrize("moment", ["refused", "stuck", "disconnected"])
def test_a_new_tab_that_may_still_be_open_keeps_the_state(start, moment):
    result, tabs = start(moment)
    assert result.startswith("BROWSER_OPERATION_FAILED: do not retry submission; retain state")
    assert tabs[:2] == PEERS and tabs[2]["id"] == "T1"
