"""The credential entry reports bounded POST outcomes from the inspected login origin."""

import json

import pytest

from slopmeister.session import browser_login as browser
from slopmeister.session import browser_runtime as runtime
from tests.support.browser_input import HELPER, node

FIXTURE = """
const {operate} = require(process.argv[1]);
const {EventEmitter} = require('node:events');
const http = require('node:http');
const fs = require('node:fs');
const scenario = process.argv[2];
const fill = JSON.parse(fs.readFileSync(0, 'utf8'));
let received = 0;
const server = http.createServer((request, response) => {
  received++;
  if (scenario === 'network' || scenario === 'network-unknown') {
    request.socket.destroy();
    return;
  }
  request.resume();
  response.writeHead(scenario === 'server' ? 500 : 401, {'X-Private': 'header-marker'});
  response.end('body-marker');
});
const login = scenario === 'foreign' ? http.createServer() : server;
const address = server => 'http://127.0.0.1:' + server.address().port;
const listen = server => new Promise(resolve => server.listen(0, '127.0.0.1', resolve));

(async () => {
  await listen(server);
  if (login !== server) await listen(login);
  try {
    const origin = address(login);
    const actions = {
      encoded: '/%63redential-marker', flags: '/v1/session',
      oversized: '/' + 'x'.repeat(256), 'hidden-token': '/sso/hidden-token-marker',
      'hidden-prefix': '/sso/tok-hidden-token-marker',
      'hidden-encoded': '/sso/tok-%68idden-token-marker',
      'hidden-double-encoded': '/sso/tok-%2568idden-token-marker',
      'encoded-markup': '/session/%3Cbad%3E%20space',
      'encoded-control': '/session/%0aInjected',
    };
    const action = actions[scenario] ?? '/session?private=query-marker';
    const page = Object.assign(new EventEmitter(), {
      url: () => origin + '/login',
      mainFrame: () => page,
      evaluateHandle: async () => ({evaluate: async (run, step) => {
        if (step.mode === 'form-action') {
          if (scenario === 'malformed') return '/%';
          if (scenario === 'oversized') return action;
        }
        return run(document, step);
      }}),
    });
    const post = () => {
      const url = address(server) + (scenario === 'reflected' ? '/' + field.value : action);
      const request = {
        method: () => 'POST', url: () => url,
        frame: () => scenario === 'unframed' ? undefined : page,
        redirectedFrom: () => null,
        headers: () => { throw Error('request headers read'); },
        postData: () => { throw Error('request body read'); },
        failure: () => ({errorText: scenario === 'network-unknown'
          ? 'untrusted failure: ' + field.value + '?query-marker' : 'net::ERR_EMPTY_RESPONSE'}),
      };
      page.emit('request', request);
      const outgoing = http.request(url, {method: 'POST'}, reply => {
        page.emit('response', {
          request: () => request,
          status: () => {
            if (scenario === 'foreign' || scenario === 'unframed')
              throw Error('unowned response read');
            return reply.statusCode;
          },
          headers: () => { throw Error('response headers read'); },
          body: () => { throw Error('response body read'); },
        });
        reply.resume();
      });
      outgoing.on('error', () => page.emit('requestfailed', request));
      outgoing.end(field.value);
    };
    class Input {
      nodeName = 'INPUT';
      type = 'password';
      isConnected = true;
      stored = '';
      get value() { return this.stored; }
      set value(value) { this.stored = value; }
      matches() { return false; }
      checkVisibility() { return true; }
      getBoundingClientRect() { return {x: 0, y: 0, width: 10, height: 10}; }
      dispatchEvent() {}
    }
    const field = new Input();
    class Element {
      constructor(attributes) { this.attributes = attributes; }
      getAttribute(name) { return this.attributes[name] ?? null; }
    }
    const button = Object.assign(new Element({}), {
      form: new Element({action}), isConnected: true, matches: () => false,
      checkVisibility: () => true,
      getBoundingClientRect: () => ({x: 20, y: 0, width: 10, height: 10}),
      click: post,
    });
    const controls = scenario === 'flags'
      ? [{type: 'checkbox', value: 'on'}, {type: 'hidden', value: '1'}]
      : scenario.startsWith('hidden-') ? [{type: 'hidden', value: 'hidden-token-marker'}] : [];
    const nodes = {'*': [field, button], '#pass': [field], '#go': [button],
      'input, select, textarea, button': [field, button, ...controls]};
    Object.assign(globalThis, {
      HTMLInputElement: Input, Element, location: {origin, pathname: '/login', href: page.url()},
      document: {baseURI: page.url(), querySelectorAll: selector => nodes[selector] || [],
        elementFromPoint: x => x >= 20 ? button : field},
    });
    fill.steps[0].origin = origin;
    const result = await operate([page], fill);
    console.log(JSON.stringify({result, received, fieldCleared: field.value === '',
      listeners: page.eventNames()}));
  } finally {
    server.close();
    if (login !== server) login.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
"""


@pytest.mark.parametrize(
    ("scenario", "posts"),
    [
        ("server", [{"status": 500, "path": "/session"}]),
        ("refused", [{"status": 401, "path": "/session"}]),
        ("network", [{"error": "net::ERR_EMPTY_RESPONSE", "path": "/session"}]),
        ("network-unknown", [{"error": "NETWORK_ERROR", "path": "/session"}]),
        ("foreign", []),
        ("reflected", [{"status": 401}]),
        ("encoded", [{"status": 401}]),
        ("unframed", []),
        ("malformed", [{"status": 401}]),
        ("oversized", [{"status": 401}]),
        ("flags", [{"status": 401, "path": "/v1/session"}]),
        ("hidden-token", [{"status": 401}]),
        ("hidden-prefix", [{"status": 401}]),
        ("hidden-encoded", [{"status": 401}]),
        ("hidden-double-encoded", [{"status": 401}]),
        ("encoded-markup", [{"status": 401}]),
        ("encoded-control", [{"status": 401}]),
    ],
    ids=[
        "500",
        "401",
        "connection",
        "unknown-error",
        "foreign",
        "reflected",
        "encoded",
        "unframed",
        "malformed",
        "oversized",
        "flags",
        "hidden-token",
        "hidden-prefix",
        "hidden-encoded",
        "hidden-double-encoded",
        "encoded-markup",
        "encoded-control",
    ],
)
def test_post_status_reports_only_safe_submit_outcomes(
    tmp_path, monkeypatch, capsys, scenario, posts
):
    monkeypatch.setattr(runtime, "owned", lambda _: tmp_path)
    monkeypatch.setattr(runtime, "metadata", lambda _: {})
    monkeypatch.setattr(runtime, "save", lambda *_: None)
    monkeypatch.setenv("BROWSER_LOGIN_PASSWORD", "credential-marker")

    def request(_root, payload):
        done = node("-e", FIXTURE, str(HELPER), scenario, payload=json.dumps(payload), fast=False)
        assert done.returncode == 0, done.stderr
        outcome = json.loads(done.stdout)
        assert outcome["received"] == 1 and outcome["fieldCleared"]
        assert outcome["listeners"] == []
        return outcome["result"]

    monkeypatch.setattr(runtime, "request", request)
    step = json.dumps(
        {
            "url": "https://login.example/login",
            "submit": "#go",
            "fields": [["#pass", "BROWSER_LOGIN_PASSWORD"]],
        }
    )
    assert browser.main(["fill", str(tmp_path), "--step", step]) == 0
    assert json.loads(capsys.readouterr().out) == {
        "result": "BROWSER_LOGIN_SUBMITTED",
        "posts": posts,
    }
