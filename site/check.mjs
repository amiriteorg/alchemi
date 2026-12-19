// Run from any directory with Node 22+ after make build.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';

const root = new URL('../', import.meta.url);
const read = file => readFileSync(new URL(file, root), 'utf8');
const page = file => read('site/public/' + file);
const home = page('index.html');
const guide = page('guide.html');
const release = 'https://github.com/amiriteorg/alchemi/releases';
const version = 'v0.1.0';
const install = 'brew install amiriteorg/tap/alchemi';
const packages = [
  'alchemi-0.1.0-aarch64-apple-darwin.dmg',
  'alchemi-0.1.0-x86_64-unknown-linux-gnu.tar.gz',
];
for (const html of [home, guide]) {
  const links = [...html.matchAll(/href="([^"]+)"/g)].map(match => match[1]);
  for (const asset of packages) {
    assert(links.includes(`${release}/download/${version}/${asset}`), asset);
  }
  assert(links.includes(`${release}/tag/${version}`), 'release and signature instructions');
  assert(html.includes(`<pre><code>${install}</code></pre>`), 'copyable Homebrew install');
  assert(!html.includes('./target/release/alchemi'), 'commands should work with the installed CLI');
}
assert(home.split('<div class="shell quick">')[1].split('</pre>')[0].includes(install));
assert(page('site.js').includes('Copy install command'));
assert(guide.split('<section id="install">')[1].split('</section>')[0].includes(install));
assert(guide.includes('<pre><code>alchemi review . --base HEAD</code></pre>'));
assert(read('README.md').includes(install));
assert(guide.includes(`${release}/download/${version}/SHA256SUMS`));
assert(guide.includes('git clone --depth 1 --branch ' + version + ' '));
assert(guide.includes('alchemi scan fixtures/checkout'));
assert(guide.includes('alchemi challenge fixtures/challenge-discount'));
assert(guide.includes('alchemi repair fixtures/audit-store'));
assert(guide.includes('/blob/' + version + '/packages/alchemi-action/example.yml'));
const files = readdirSync(new URL('site/public/', root));
assert.deepEqual(files.sort(), [
  '404.html', '_headers', 'alchemi.webp', 'guide.html', 'index.html',
  'mark.webp', 'site.js', 'style.css',
]);

for (const html of [home, guide, page('404.html')]) {
  for (const [, href] of html.matchAll(/<[a-z]+ [^>]*?(?:href|src)="([^"]+)"/g)) {
    if (href.startsWith('#')) {
      assert(html.includes('id="' + href.slice(1) + '"'), href);
    } else {
      const url = new URL(href, 'https://alchemi.sh/');
      if (url.origin === 'https://alchemi.sh') {
        const name = url.pathname.slice(1) || 'index.html';
        const path = name === 'guide' ? 'guide.html' : name;
        assert(files.includes(path), path);
        if (url.hash) assert(page(path).includes('id="' + url.hash.slice(1) + '"'), href);
      } else {
        assert(href.startsWith('https://github.com/amiriteorg/alchemi'), href);
      }
    }
  }
}

for (const sample of ['checkout', 'profile', 'math']) {
  const section = home.split('<article id="' + sample + '">')[1].split('</article>')[0];
  const run = spawnSync('./target/release/alchemi', ['scan', 'fixtures/' + sample], {
    cwd: root, encoding: 'utf8',
  });
  assert.equal(run.status, 1, run.error?.message ?? run.stderr);
  const findings = JSON.parse(run.stdout);
  assert.equal(findings.length, 1);
  const { location, title, impact, severity } = findings[0];
  const line = read('fixtures/' + sample + '/' + location.file).split('\n')[location.startLine - 1];
  const example = section.split('<pre><code>')[1].split('</code>')[0]
    .replaceAll(/<\/?mark>/g, '').replaceAll('&lt;', '<').replaceAll('&gt;', '>');
  assert.equal(example, line.trim());
  for (const value of [location.file + ':' + location.startLine, title, impact, severity]) {
    assert(section.toLowerCase().includes(value.toLowerCase()), value);
  }
  assert(home.includes('aria-controls="' + sample + '"'));
}

const cases = JSON.parse(read('fixtures/audit-store/alchemi.audit.json'))
  .requirements.flatMap(requirement => requirement.cases);
for (const { args: [cart], expect } of cases) {
  assert(guide.includes('<th scope="row">$' + cart + '</th><td>$' + expect + '</td>'));
}
console.log('Public assets, release links, guide commands, CLI findings and shipping expectations match.');
