// The text of a question as markup. An agent writes it, and it may hold what the agent read elsewhere, so it is untrusted.
// Every character is escaped first, and only the tags written in this file are added afterwards. A link takes http and https addresses only.
export const esc = s => String(s).replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);

const URL_RE = 'https?:\\/\\/(?:(?!&#(?:34|39|60|62);)[^\\s\\u0000])+';
const anchor = (u, w = u) => `<a href="${u}" target="_blank" rel="noopener noreferrer">${w}</a>`;
// Strip trailing sentence punctuation, unbalanced closing delimiters, and (in Markdown) emphasis asterisks.
function trimUrl(raw, mdMarks) {
  let u = raw, tail = '';
  for (;;) {
    const last = u.at(-1);
    if (!last) return [u, tail];
    if (/[.,:!?]/.test(last) || (mdMarks && last === '*') || (last === ';' && !/&#\d+;$/.test(u))) { tail = last + tail; u = u.slice(0, -1); continue; }
    const open = {')': '(', ']': '[', '}': '{'}[last];
    if (open && u.split(last).length > u.split(open).length) { tail = last + tail; u = u.slice(0, -1); continue; }
    return [u, tail];
  }
}
const linkBare = (s, put, links, mdMarks = false) => s
  .replace(new RegExp(`&#60;(${URL_RE})&#62;`, 'g'), (_, u) => put(links ? anchor(u) : u))
  .replace(new RegExp(`(^|[\\s([{:=\u0000*]|&#(?:34|39|60);)(${URL_RE})`, 'g'), (all, p, raw) => {
    const [u, tail] = trimUrl(raw, mdMarks);
    return /^https?:\/\/[^\s/.]/.test(u) ? `${p}${put(links ? anchor(u) : u)}${tail}` : all;
  });

// Plain text with only bare http(s) URLs linked, for structured fields that must not parse Markdown emphasis or code.
export function linkify(s) { const kept = [], put = h => `\u0000${kept.push(h) - 1}\u0000`;
  return linkBare(esc(String(s).replace(/\u0000/g, '')), put, true).replace(/\u0000(\d+)\u0000/g, (_, i) => kept[i]); }

// The marks inside one line: code, links, bold and italic. Set `links` false inside a button, because HTML forbids links inside buttons.
export function inline(s, links = true) { const kept = [], put = h => `\u0000${kept.push(h) - 1}\u0000`;
  const withLinks = linkBare(
    esc(String(s).replace(/\u0000/g, ''))
      .replace(/`([^`\n]+)`/g, (_, c) => put(`<code>${c.replace(/\//g, '/<wbr>')}</code>`)) // code first, so its content takes no other mark
      .replace(/\[([^\]\n]+)\]\((https?:\/\/(?:(?!&#(?:34|39|60|62);)[^\s)])+)\)/g, (_, w, u) => put(links ? anchor(u, w) : w)),
    put, links, true);
  return withLinks
    .replace(/\*\*([^*\n]+)\*\*/g, '<b>$1</b>').replace(/(^|[\s(])\*([^*\s][^*\n]*)\*(?=[\s).,;:!?]|$)/gm, '$1<i>$2</i>')
    .replace(/\u0000(\d+)\u0000/g, (_, i) => kept[i]); }

// `rows` has the header row first.
export const table = rows => `<div class="tw" tabindex="0"><table><tr>${rows[0].map(h => `<th>${inline(h)}</th>`).join('')}</tr>${rows.slice(1).map(r => `<tr>${r.map(c => `<td>${inline(c)}</td>`).join('')}</tr>`).join('')}</table></div>`;

// Markdown as agents write it: paragraphs with their line breaks, headings, lists, quotes, tables and fenced code.
export function md(src) { const L = String(src).replace(/\r\n?/g, '\n').split('\n'), out = [], lines = h => h.replace(/\n/g, '<br>'); let i = 0, m;
  const FENCE = /^\s*```\s*([\w+-]*)\s*$/, HEAD = /^#{1,6}\s+(.*)$/, ITEM = /^\s*(?:[-*]|\d+[.)])\s+(.*)$/, QUOTE = /^\s*>\s?/, ROW = /^\s*\|.*\|\s*$/, RULE = /^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$/;
  const cells = l => l.trim().replace(/^\||\|$/g, '').split('|').map(c => c.trim()), tableAt = k => ROW.test(L[k]) && k + 1 < L.length && RULE.test(L[k + 1]);
  const block = k => !L[k].trim() || FENCE.test(L[k]) || HEAD.test(L[k]) || ITEM.test(L[k]) || QUOTE.test(L[k]) || tableAt(k);
  while (i < L.length) { const l = L[i];
    if (!l.trim()) { i++; continue; }
    if ((m = FENCE.exec(l))) { const b = []; i++; while (i < L.length && !FENCE.test(L[i])) b.push(L[i++]); i++; out.push(`<pre tabindex="0"${m[1] ? ` data-lang="${m[1]}"` : ''}><code>${esc(b.join('\n'))}</code></pre>`); continue; }
    if ((m = HEAD.exec(l))) { out.push(`<h4>${inline(m[1])}</h4>`); i++; continue; }
    if (tableAt(i)) { const rows = [cells(l)]; i += 2; while (i < L.length && ROW.test(L[i])) rows.push(cells(L[i++])); out.push(table(rows)); continue; }
    if (ITEM.test(l)) { const ord = /^\s*\d/.test(l), it = []; while (i < L.length && (m = ITEM.exec(L[i])) && /^\s*\d/.test(L[i]) === ord) { it.push(m[1]); i++; while (i < L.length && /^\s{2,}\S/.test(L[i]) && !ITEM.test(L[i])) it[it.length - 1] += '\n' + L[i++].trim(); }
      out.push(`<${ord ? 'ol' : 'ul'}>${it.map(x => `<li>${lines(inline(x))}</li>`).join('')}</${ord ? 'ol' : 'ul'}>`); continue; }
    if (QUOTE.test(l)) { const b = []; while (i < L.length && QUOTE.test(L[i])) b.push(L[i++].replace(QUOTE, '')); out.push(`<blockquote>${lines(inline(b.join('\n')))}</blockquote>`); continue; }
    const p = [L[i++]]; while (i < L.length && !block(i)) p.push(L[i++]);
    out.push(`<p>${lines(inline(p.join('\n')))}</p>`); }
  return out.join(''); }
