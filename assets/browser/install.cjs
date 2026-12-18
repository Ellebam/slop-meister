'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');

// On macOS foreground tabs steal focus and the operator's keystrokes.
// Recheck both pinned sites before changing either one.
function backgroundTabs(bundle) {
    let source = fs.readFileSync(bundle, 'utf8');
    const create = '"Target.createTarget", { url: "about:blank", browserContextId: this._browserContextId';
    const missing = 'throw new Error(`Tab ${index} not found`);\n';
    for (const [before, after] of [
        [create + ' }', create + ', background: true }'],
        [missing + '        await tab2.page.bringToFront();\n', missing],
    ]) {
        if (source.split(before).length !== 2)
            throw new Error('BROWSER_PATCH_FAILED: check the pinned tab code');
        source = source.replace(before, after);
    }
    fs.writeFileSync(bundle, source);
}

function install() {
    process.umask(0o077);
    const data = process.env.XDG_DATA_HOME ?? path.join(process.env.HOME, '.local/share');
    if (!path.isAbsolute(data)) throw new Error('BROWSER_DATA_DIRECTORY_REFUSED');
    const prefix = path.join(data, 'slopmeister/playwright');
    let dir = '/';
    for (const part of prefix.split('/').filter(Boolean)) {
        dir = path.join(dir, part);
        try {
            fs.mkdirSync(dir);
        } catch (e) {
            if (e.code !== 'EEXIST') throw e;
            if (!fs.lstatSync(dir).isDirectory()) throw new Error('linked page-tool destination refused');
        }
    }
    for (const file of ['package.json', 'package-lock.json']) {
        const dest = path.join(prefix, file);
        fs.rmSync(dest, { force: true });
        fs.copyFileSync(path.join(__dirname, '../home/playwright', file), dest, fs.constants.COPYFILE_EXCL);
    }
    execFileSync('npm', ['ci', '--ignore-scripts', '--no-audit', '--no-fund', '--prefix', prefix],
        { stdio: 'inherit' });
    if (process.platform === 'darwin')
        backgroundTabs(path.join(prefix, 'node_modules/playwright-core/lib/coreBundle.js'));
}

if (require.main === module) install();
module.exports = { backgroundTabs };
