const setNotice = text => document.querySelector('#notice').textContent = text;
document.querySelectorAll('.tab').forEach(button => button.addEventListener('click', () => {
  document.querySelectorAll('.tab,.section').forEach(item => item.classList.remove('active'));
  button.classList.add('active'); document.querySelector(`#${button.dataset.section}`).classList.add('active');
}));
document.querySelectorAll('.report-tab').forEach(button => button.addEventListener('click', () => {
  document.querySelectorAll('.report-tab,.report-view').forEach(item => item.classList.remove('active'));
  button.classList.add('active'); document.querySelector(`#${button.dataset.report}`).classList.add('active');
}));
document.querySelector('#save-universe').addEventListener('click', () => {
  const name = document.querySelector('#universe-name').value.trim();
  const sources = document.querySelector('#universe-sources').value.trim();
  if (!name || !sources) return setNotice('Name the Universe Set and select at least one source.');
  const row = document.createElement('div'); row.className = 'saved-item';
  row.innerHTML = `<span>${name}</span><span><button class="secondary load-universe">Load Universe Set</button><button class="danger delete-universe">Delete Universe Set</button></span>`;
  document.querySelector('#saved-universes').append(row); setNotice('Saved named Universe Set locally.');
});
document.querySelector('#saved-universes').addEventListener('click', event => {
  if (event.target.classList.contains('delete-universe')) { event.target.closest('.saved-item').remove(); setNotice('Deleted named Universe Set locally.'); }
  if (event.target.classList.contains('load-universe')) setNotice('Loaded named Universe Set locally.');
});
document.querySelectorAll('.watchlist,.add-snapshot').forEach(button => button.addEventListener('click', () => {
  const box = document.querySelector('#universe-sources'); const source = button.classList.contains('add-snapshot') ? 'Snapshot: High Turnover Breakouts' : button.textContent;
  if (!box.value.split('\n').includes(source)) box.value += `${box.value ? '\n' : ''}${source}`;
  setNotice(`Added ${source} to Universe Set.`);
}));
document.querySelector('#save-query').addEventListener('click', () => setNotice('Saved query locally.'));
document.querySelector('#run-snapshot').addEventListener('click', () => setNotice('Saved immutable screener snapshot locally.'));
document.querySelector('#save-strategy').addEventListener('click', () => setNotice('Saved immutable strategy version locally.'));
document.querySelector('#run-test').addEventListener('click', () => { setNotice('Example report is displayed; this static preview does not run market data.'); document.querySelector('[data-section="reports"]').click(); });
