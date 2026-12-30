// Lints the named files with the project's own ESLint config, without type information.
// Usage: node eslint_changed.mjs <config folder> <file>...
import { createRequire } from 'node:module';
import path from 'node:path';

const [folder, ...files] = process.argv.slice(2);
process.chdir(folder);
const { ESLint } = createRequire(path.resolve('package.json'))('eslint');

const probe = new ESLint();
const typedOff = {};
const linted = [];

for (const file of files) {
  const config = (await probe.isPathIgnored(file)) ? undefined : await probe.calculateConfigForFile(file);
  if (!config) continue;
  linted.push(file);
  for (const [prefix, plugin] of Object.entries(config.plugins ?? {})) {
    for (const [name, rule] of Object.entries(plugin.rules ?? {})) {
      if (rule?.meta?.docs?.requiresTypeChecking) typedOff[prefix === '@' ? name : `${prefix}/${name}`] = 'off';
    }
  }
}

if (linted.length === 0) {
  console.log('no changed file here is linted by the ESLint config');
} else {
  const eslint = new ESLint({
    globInputPaths: false,
    overrideConfig: [
      {
        languageOptions: { parserOptions: { projectService: false, project: false } },
        // a disable comment for a typed rule reads as unused once that rule is off
        linterOptions: { reportUnusedDisableDirectives: 'off' },
        rules: typedOff,
      },
    ],
  });
  const results = await eslint.lintFiles(linted);
  const formatter = await eslint.loadFormatter('stylish');
  const text = await formatter.format(results);
  if (text) console.log(text);
  process.exitCode = results.some((result) => result.errorCount > 0) ? 1 : 0;
}
