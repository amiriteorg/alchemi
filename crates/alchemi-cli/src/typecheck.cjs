// Embedded by the CLI. Accept only the explicit compiler file and scan root.
// Compiler messages can contain source literals. Send just codes and positions.
const path = require("node:path");
const [compiler, root] = process.argv.slice(1);
const ts = require(compiler);

function fail(code) {
  process.exitCode = 2;
  process.stdout.write(String(code));
}

function check() {
  const filename = path.join(root, "tsconfig.json");
  const config = ts.readConfigFile(filename, ts.sys.readFile);
  if (config.error) return fail(config.error.code);
  const parsed = ts.parseJsonConfigFileContent(config.config, ts.sys, root, {}, filename);
  if (parsed.errors.length) return fail(parsed.errors[0].code);
  // A solution build needs dependency ordering and potentially generated files.
  if (parsed.projectReferences?.length) return fail("references");

  const program = ts.createProgram({
    rootNames: parsed.fileNames,
    options: { ...parsed.options, noEmit: true },
  });
  const result = [];
  for (const diagnostic of ts.getPreEmitDiagnostics(program)) {
    if (diagnostic.category !== ts.DiagnosticCategory.Error) continue;
    const { file, start, code, length } = diagnostic;
    if (!file || start === undefined) return fail(code);
    const pos = file.getLineAndCharacterOfPosition(start);
    const end = file.getLineAndCharacterOfPosition(start + Math.max(0, (length ?? 0) - 1));
    result.push({
      file: file.fileName, line: pos.line + 1, column: pos.character + 1,
      end: end.line + 1, code,
    });
  }
  process.stdout.write(JSON.stringify(result));
}

check();
