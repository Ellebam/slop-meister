// Builds the answer line from the chosen letters and typed words only. It sends nothing.
const bar = document.querySelector('.answer'), line = bar.querySelector('output'), say = bar.querySelector('p');
const asks = [...document.querySelectorAll('.ask')];
const show = () => {
  const done = [], open = [];
  for (const ask of asks) {
    const pick = ask.querySelector('input:checked'), [own, note] = ask.querySelectorAll('textarea');
    const mine = pick?.value === own.dataset.letter;
    if (!pick || (mine && !own.value.trim())) { open.push(ask.dataset.number); continue; }
    done.push(ask.dataset.number + pick.value + (mine ? ': ' + JSON.stringify(own.value) : '') +
      (note.value.trim() ? ' note: ' + JSON.stringify(note.value) : ''));
  }
  line.textContent = done.join('; ');
  say.textContent = open.length ? bar.dataset.open + ' ' + open.join(', ') : bar.dataset.ready;
  bar.querySelector('button').disabled = !done.length;
  document.body.style.paddingBottom = bar.offsetHeight + 'px';
};
for (const ask of asks) {
  const own = ask.querySelector('textarea');
  own.addEventListener('input', () => { if (own.value) ask.querySelector(`input[value="${own.dataset.letter}"]`).checked = true; });
  ask.addEventListener('input', show);
}
addEventListener('resize', show);
bar.querySelector('button').addEventListener('click', async () => {
  let ok = true;
  try { await navigator.clipboard.writeText(line.textContent); } catch {
    getSelection().selectAllChildren(line);
    try { ok = document.execCommand('copy'); } catch { ok = false; }
  }
  say.textContent = ok ? bar.dataset.copied : bar.dataset.failed;
});
show();
