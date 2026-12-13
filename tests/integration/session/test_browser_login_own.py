"""The page helper reads, fills and closes only this session's tab and the popups it opened."""

import json

import pytest

from slopmeister.session import browser_runtime as runtime
from slopmeister.session import browser_state as state
from tests.support.browser_input import HELPER, node

# Five tabs of one profile: a peer's tab, the own tab T1, its popup, the popup's popup, and a popup
# of the peer. Each shows an alert, so Chrome never answers a detach. A tab in "silent" gives its
# page no identity, one in "late" has no page yet, one in "stuck" ignores its close, and one in
# "gone" is closed.
PAGES = """
const {route}=require(process.argv[1]);
const {silent=[],late=[],stuck=[],gone=[],...request}=JSON.parse(process.argv[2]);
const closed=[];
const tabs={T0:undefined,T1:undefined,T2:'T1',T3:'T2',T4:'T0'};
const open=()=>Object.keys(tabs).filter(id=>!gone.includes(id)&&!closed.includes(id));
const chrome=async(method,{targetId}={})=>{
 if(method==='Target.closeTarget')return void(stuck.includes(targetId)||closed.push(targetId));
 return {targetInfos:open().map(id=>({targetId:id,openerId:tabs[id]}))}};
const browser=()=>({newBrowserCDPSession:async()=>({send:chrome})});
const page=id=>({frames:()=>[],url:()=>`https://${id.toLowerCase()}.example/p`,
 context:()=>({browser,newCDPSession:async()=>({detach:()=>new Promise(()=>{}),send:async()=>{
  if(silent.includes(id))throw Error('no answer');return {targetInfo:{targetId:id}}}})})});
route(open().filter(id=>!late.includes(id)).map(page),request).then(
 result=>console.log(JSON.stringify({result,closed})),
 error=>console.log(JSON.stringify({error:error.message,closed})));
"""


def run(**request):
    request = {"own": "T1", "selectors": [], **request}
    done = node("-e", PAGES, str(HELPER), json.dumps(request))
    assert done.returncode == 0 and done.stdout, done.stderr
    return json.loads(done.stdout)


@pytest.mark.parametrize("silent", [[], ["T0"], ["T0", "T4"]])
def test_a_check_reads_the_own_tab_and_its_popups_beside_any_peer_tab(silent):
    found = run(action="filled", silent=silent)["result"]
    assert found == {"result": "EMPTY", "pages": 3, "address": "https://t1.example/p"}


@pytest.mark.parametrize("silent", ["T1", "T2", "T3"])
def test_an_own_tab_that_cannot_be_identified_stops_the_step(silent):
    """Its credential field would otherwise stay unread while the step goes on."""
    assert run(action="filled", silent=[silent]) == {"error": "PAGE_UNKNOWN", "closed": []}


@pytest.mark.parametrize(
    ("action", "result"), [("filled", "PAGE_LOST"), ("fill", "BROWSER_BLOCKED")]
)
def test_a_lost_own_tab_reads_and_fills_nothing(action, result):
    steps = [{"origin": "https://t1.example", "path": "/p"}]
    found = run(action=action, gone=["T1", "T2", "T3"], steps=steps)["result"]
    assert found["result"] == result
    if action == "fill":
        assert found["credential_input"] is False


@pytest.mark.parametrize("tabs", [{}, {"late": ["T3"]}, {"silent": ["T1", "T2"]}])
def test_close_ends_the_own_tab_and_its_popups_and_nothing_else(tabs):
    """A popup without its first response, or without an answer, is closed too."""
    closed = ["T1", "T2", "T3"]
    assert run(action="close", **tabs) == {"result": {"result": "CLOSED"}, "closed": closed}


def test_close_is_unconfirmed_while_chrome_still_shows_an_own_tab():
    ended = run(action="close", stuck=["T2"])
    assert ended == {"error": "PAGE_OPERATION_FAILED", "closed": ["T1", "T3"]}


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
};
const visit=(url,limit)=>{note('T1',{url,limit});if(moment==='arrived')gone('T1')};
let connected=true;
const reach=()=>{if(!connected)throw Error('no connection')};
const chrome=async(method,{targetId}={})=>{
 if(method!=='Target.closeTarget')return {targetInfos:read().tabs.map(tab=>({targetId:tab.id}))};
 if(moment!=='stuck'&&connected)gone(targetId)};
const browser=()=>({newBrowserCDPSession:async()=>{reach();return {send:chrome}}});
const made={};
const page=id=>made[id]??={isClosed:()=>!connected||!here(id),frames:()=>[],
 url:()=>read().tabs.find(tab=>tab.id===id).url,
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
  return page('T1')}};
const connect=async()=>{process.uptime=()=>12;return {contexts:()=>[context]}};
module.exports={chromium:{connect},moment,read,gone};
"""
# The page tool of this session holds only its own tab, unless its filter does not work.
TOOL = """
const {moment,read,gone}=require('./library.js');
const [command]=process.argv.slice(2).filter(word=>!word.startsWith('-s='));
if(command==='attach'&&moment==='attached')gone('T1');
const held=read().tabs.filter(tab=>tab.id==='T1'||moment==='unfiltered');
if(command==='tab-list'&&!held.length)process.exit(1);
if(command==='tab-list')held.forEach(({url},i)=>
 console.log(`- ${i}:${i?'':' (current)'} [](${url})`));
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
    ("moment", "reason"),
    [
        ("attached", runtime.UNANSWERED),
        ("unfiltered", "BROWSER_START_FAILED: the page tool still holds other tabs"),
        ("arrived", "BROWSER_START_FAILED: " + runtime.TAB_LOST),
        ("disconnected", "BROWSER_START_FAILED: " + runtime.TAB_LOST),
        ("stalled", "BROWSER_START_FAILED: the page did not load"),
        ("unreachable", "BROWSER_START_FAILED: net::ERR_FAILED"),
    ],
)
def test_a_start_that_fails_closes_its_own_tab_and_no_other(start, tmp_path, moment, reason):
    result, tabs = start(moment)
    assert result == f"{reason}; the state is closed"
    assert tabs == PEERS and not list(tmp_path.glob(state.PREFIX + "*"))


@pytest.mark.parametrize("moment", ["refused", "stuck"])
def test_a_new_tab_that_may_still_be_open_keeps_the_state(start, moment):
    result, tabs = start(moment)
    assert "; retain state" in result
    assert tabs[:2] == PEERS and tabs[2]["id"] == "T1"
