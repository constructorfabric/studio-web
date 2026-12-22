/**
 * What a source file says in its code, read by TypeScript's own parser: its
 * string literals and the modules it imports. For the ratchets that look
 * through the core's code for a kit (`app/kitImports.test.ts`,
 * `app/shellNamesNoKit.test.ts`).
 *
 * A parser, not a pattern: a comment is never code, so a doc's example is no
 * import and no literal; and a `/*` inside a string (a glob such as
 * `'../kits/*\/shell/src/index.ts'`), a regular expression or JSX text starts
 * no comment that would hide the code after it.
 */
import ts from 'typescript';

function parse(file: string, text: string): ts.SourceFile {
  const kind = /\.tsx$/.test(file)
    ? ts.ScriptKind.TSX
    : /\.[cm]?ts$/.test(file)
      ? ts.ScriptKind.TS
      : /\.jsx$/.test(file)
        ? ts.ScriptKind.JSX
        : ts.ScriptKind.JS;
  return ts.createSourceFile(
    file,
    text,
    { languageVersion: ts.ScriptTarget.Latest, jsDocParsingMode: ts.JSDocParsingMode.ParseNone },
    false,
    kind
  );
}

/**
 * The file's string literals, as written between their quotes. A template
 * literal gives each part between its `${…}` on its own, so a route after an
 * expression starts a part.
 */
export function stringLiterals(file: string, text: string): string[] {
  const source = parse(file, text);
  const out: string[] = [];
  const visit = (node: ts.Node): void => {
    switch (node.kind) {
      case ts.SyntaxKind.StringLiteral:
      case ts.SyntaxKind.NoSubstitutionTemplateLiteral:
      case ts.SyntaxKind.TemplateTail:
        // `'…'`, `` `…` `` and `}…` `` ` ``: one character either side.
        out.push(text.slice(node.getStart(source) + 1, node.end - 1));
        break;
      case ts.SyntaxKind.TemplateHead:
      case ts.SyntaxKind.TemplateMiddle:
        // `` ` ``…`${` and `}…${`: one character before, two after.
        out.push(text.slice(node.getStart(source) + 1, node.end - 2));
        break;
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return out;
}

/** Calls whose first argument names a module: `require`, and what a test mocks or reads through. */
const LOADERS = new Set(['require', 'mock', 'doMock', 'unmock', 'importActual', 'importMock']);

/**
 * What a source imports, by specifier: `import … from`, `export … from`, a
 * side-effect `import`, `import()` (in code and in a type), `require()`,
 * `import.meta.glob` (each of its patterns) and what a test mocks or reads
 * through (`vi.mock`, `vi.importActual`).
 */
export function moduleSpecifiers(file: string, text: string): string[] {
  const source = parse(file, text);
  const out: string[] = [];
  const named = (node: ts.Node | undefined): void => {
    if (!node) return;
    if (ts.isStringLiteralLike(node)) out.push(node.text);
    else if (ts.isArrayLiteralExpression(node)) node.elements.forEach(named);
  };
  const visit = (node: ts.Node): void => {
    if (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) {
      named(node.moduleSpecifier);
    } else if (ts.isImportEqualsDeclaration(node) && ts.isExternalModuleReference(node.moduleReference)) {
      named(node.moduleReference.expression);
    } else if (ts.isImportTypeNode(node) && ts.isLiteralTypeNode(node.argument)) {
      named(node.argument.literal);
    } else if (ts.isCallExpression(node)) {
      const callee = node.expression;
      if (
        callee.kind === ts.SyntaxKind.ImportKeyword ||
        (ts.isIdentifier(callee) && LOADERS.has(callee.text)) ||
        (ts.isPropertyAccessExpression(callee) &&
          (LOADERS.has(callee.name.text) || (callee.name.text === 'glob' && ts.isMetaProperty(callee.expression))))
      ) {
        named(node.arguments[0]);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return out;
}
