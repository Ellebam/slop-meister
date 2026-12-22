// A disposable CA and two loopback readers for the system curl tests.
import { execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:https'
import { once } from 'node:events'

function prepare() {
  const openssl = (...args) => execFileSync('openssl', args, { stdio: 'ignore', timeout: 15000 })
  openssl('req', '-new', '-x509', '-nodes', '-newkey', 'rsa:2048', '-days', '1',
    '-subj', '/CN=Disposable', '-out', 'ca.crt', '-keyout', 'ca.key')
  for (const key of ['server', 'client']) {
    openssl('req', '-new', '-nodes', '-newkey', 'rsa:2048', '-subj', '/CN=' + key,
      '-out', key + '.csr', '-keyout', key + '.key')
    writeFileSync('ext', 'subjectAltName=IP:127.0.0.1\nextendedKeyUsage=' + key + 'Auth\n')
    openssl('x509', '-req', '-days', '1', '-in', key + '.csr', '-CA', 'ca.crt',
      '-CAkey', 'ca.key', '-CAcreateserial', '-out', key + '.crt', '-extfile', 'ext')
  }
  const opts = process.platform === 'linux' ? ['-legacy'] : []
  openssl('pkcs12', '-export', ...opts, '-inkey', 'client.key', '-in', 'client.crt',
    '-out', 'client.p12', '-passout', 'pass:test-only')
}

// Image routes answer only a request without credentials.
function image(req, res) {
  if (req.headers.authorization || req.headers.cookie) return res.writeHead(403).end()
  const png = Buffer.from('89504e470d0a1a0a00', 'hex')
  if (req.url === '/image/moved') return res.writeHead(302, { location: '/image/ok' }).end()
  if (req.url === '/image/declared') return res.writeHead(200, { 'content-length': 1 << 30 }).write(png)
  if (req.url === '/image/slow') return
  if (req.url === '/image/endless') {
    const timer = setInterval(() => res.write(Buffer.alloc(65536)), 1)
    return res.on('close', () => clearInterval(timer))
  }
  if (req.url === '/image/ok?signature=private') return res.end(png)
  res.writeHead(404).end()
}

async function serve(mutual) {
  const server = createServer({
    cert: readFileSync('server.crt'), key: readFileSync('server.key'),
    ca: readFileSync('ca.crt'), requestCert: mutual, rejectUnauthorized: true,
    maxVersion: mutual && process.platform === 'darwin' ? 'TLSv1.2' : 'TLSv1.3',
  }, (req, res) => {
    const auth = req.headers.authorization
    if (req.url.startsWith('/image/')) return image(req, res)
    if (auth !== 'Bearer inert-test') return res.writeHead(403).end()
    if (req.url === '/redirect') return res.writeHead(302, { location: '/rest/api/2/myself' }).end()
    const body = { name: 'test-user', client: req.socket.authorized }
    if (req.url === '/echo') body.echo = auth
    res.end(JSON.stringify(body))
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  return server
}

process.umask(0o077)
const [mode, dir, ...extra] = process.argv.slice(2)
if (mode === '--prepare' && dir && !extra.length) {
  mkdirSync(dir, { mode: 0o700 })
  process.chdir(dir)
  prepare()
} else if (!mode || (mode === '--serve' && !dir)) {
  if (!mode) prepare()
  const servers = [await serve(false), await serve(true)]
  console.log(...servers.map(s => s.address().port))
  for await (const _ of process.stdin) break
  for (const server of servers) server.close()
} else {
  throw Error('expected --prepare NEW_DIRECTORY or --serve')
}
