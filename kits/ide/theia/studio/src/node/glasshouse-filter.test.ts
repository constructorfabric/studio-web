/** @jest-environment node */

import { VendorCodeIndex, filterChatRequest } from './glasshouse-filter';

const source = [
    'export function priceWithTax(amount: number, rate: number): number {',
    '    const tax = Math.round(amount * rate * 100) / 100;',
    '    if (tax < 0) {',
    '        throw new Error("negative tax");',
    '    }',
    '    return amount + tax;',
    '}',
].join('\n');

function index(): VendorCodeIndex {
    const built = new VendorCodeIndex();
    built.add('src/price.ts', source);
    return built;
}

it('replaces a run of workspace code, also when the read tool numbered its lines', () => {
    const numbered = source.split('\n').map((line, at) => `${at + 1}: ${line}`).join('\n');
    const result = index().filter(`Here is the file:\n${numbered}\nWhat does it do?`);
    expect(result.text).toBe('Here is the file:\n[vendor code: src/price.ts#L1-7]\nWhat does it do?');
    expect(result.spans).toEqual(['src/price.ts#L1-7']);
});

it('leaves new code, single common lines and prose alone', () => {
    const text = 'Add a function:\nexport function discount(amount: number): number {\n    return amount * 0.9;\n}\n    }\n';
    expect(index().filter(text)).toEqual({ text, spans: [], secrets: 0 });
});

it('removes secrets and filters tool results and earlier tool calls of a chat request', () => {
    const body = JSON.stringify({
        model: 'm',
        messages: [
            { role: 'user', content: 'my key is sk-abcdefghijklmnopqrstuvwxyz012345' },
            { role: 'assistant', tool_calls: [{ function: { name: 'edit', arguments: JSON.stringify({ oldString: source, newString: 'x' }) } }] },
            { role: 'tool', content: [{ type: 'text', text: source }] },
        ],
    });
    const filtered = filterChatRequest(body, index());
    const request = JSON.parse(filtered.body);
    expect(request.messages[0].content).toBe('my key is [secret removed]');
    expect(JSON.parse(request.messages[1].tool_calls[0].function.arguments).oldString).toBe('[vendor code: src/price.ts#L1-7]');
    expect(request.messages[2].content[0].text).toBe('[vendor code: src/price.ts#L1-7]');
    expect(filtered.secrets).toBe(1);
    expect(filtered.spans).toHaveLength(2);
});

it("removes the session's own secrets by value before the model sees them", () => {
    const built = new VendorCodeIndex(['npm_MirrorReadOnly0123456789']);
    const body = JSON.stringify({ model: 'm', messages: [{ role: 'tool', content: '//npm.example.com/:_authToken=npm_MirrorReadOnly0123456789' }] });
    const filtered = filterChatRequest(body, built);
    expect(JSON.parse(filtered.body).messages[0].content).toBe('//npm.example.com/:_authToken=[secret removed]');
    expect(filtered.secrets).toBe(1);
});
