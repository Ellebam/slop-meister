"""The page tool's tab filter drops every tab of another session before the page tool uses one."""

import json

import pytest

from slopmeister.session import browser_state as state
from tests.support.browser_input import node

FILTER = state.CHECKOUT_SCRIPTS / "own-tabs.cjs"
# A page tool like the pinned one: it holds each tab its context announces, drops a closed one and
# saves downloads. The keeper's tab K and the peer's tab P are open before the own tab T1. The
# peer's identity reply is late, so every other tab is decided first when nothing waits for it.
# Chrome reports each new tab and its opener after the filter asks for it. WAIT still waits for its
# first response, so the page tool never hears of it.
TOOL = """
process.env.BROWSER_OWN_TAB='T1';
const {EventEmitter}=require('node:events');
const filter=require(process.argv[1]).default;
const pause=ms=>new Promise(done=>setTimeout(done,ms));
const held=[],saved=[],closed=[],open=[],chrome=new EventEmitter();
let discover=false;
const created=({id,opener})=>discover&&chrome.emit('Target.targetCreated',
 {targetInfo:{targetId:id,openerId:opener}});
chrome.send=async(method,{targetId})=>method==='Target.closeTarget'
 ?open.find(page=>page.id===targetId).close():(discover=true,open.forEach(created));
const context=Object.assign(new EventEmitter(),{pages:()=>[...open],
 browser:()=>({newBrowserCDPSession:async()=>chrome}),
 newPage:async()=>add('STRAY'),
 newCDPSession:async page=>({detach:()=>new Promise(()=>{}),send:async()=>{
  if(page.id==='P')await pause(40);
  if(page.id==='DEAD')throw Error('gone');
  return {targetInfo:{targetId:page.id}}}})});
const add=(id,opener)=>{
 const page=Object.assign(new EventEmitter(),{id,opener,context:()=>context,
  isClosed:()=>!open.includes(page),
  close:async()=>{if(!open.includes(page))return;open.splice(open.indexOf(page),1);closed.push(id);
   page.emit('close',page)}});
 open.push(page);created(page);if(id!=='WAIT')context.emit('page',page);return page};
const hold=page=>{held.push(page);
 page.on('close',()=>{const at=held.indexOf(page);if(at>=0)held.splice(at,1)});
 page.on('download',()=>saved.push(page.id));page.on('dialog',()=>{});
 page.ready=filter({page})};
const ids=()=>held.map(page=>page.id);
(async()=>{
 const [keeper,peer,own]=['K','P','T1'].map(id=>add(id));
 context.pages().forEach(hold);context.on('page',hold);
 await held[0].ready;
 const first=ids();
 const popup=add('T2','T1'),nested=add('T3','T2'),theirs=add('P2','P');add('DEAD','T1');
 await popup.close();
 const late=add('T4','T3');add('WAIT','T4');
 await pause(80);
 const then=ids();
 for(const page of [peer,theirs,own])page.emit('download');
 const alerts=peer.listenerCount('dialog');
 await own.close();await pause(5);
 const stray=await context.newPage().catch(error=>error.message);
 console.log(JSON.stringify({first,then,saved,alerts,closed,stray,last:ids()}));
})();
"""


@pytest.fixture(scope="module")
def seen():
    done = node("-e", TOOL, str(FILTER), fast=False)
    assert done.returncode == 0 and done.stdout, done.stderr
    return json.loads(done.stdout)


def test_only_the_own_tab_is_left_before_the_first_tab_is_ready(seen):
    """The attach reads the current tab at once, so a late reply must not leave a peer's tab."""
    assert seen["first"] == ["T1"]


def test_later_tabs_are_held_only_when_their_opener_is_own(seen):
    assert seen["then"] == ["T1", "T3", "T4"], "a nested popup stays when its opener has closed"


def test_a_download_of_a_peer_is_not_saved_and_its_alert_is_not_dismissed(seen):
    assert seen["saved"] == ["T1"] and seen["alerts"] == 1


def test_the_popups_end_with_the_own_tab_and_no_new_tab_opens(seen):
    assert seen["closed"] == ["T2", "T1", "T3", "DEAD", "T4", "WAIT"] and seen["last"] == []
    assert seen["stray"] == "this session has no tab"
