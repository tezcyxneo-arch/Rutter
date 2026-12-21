const vscode = require("vscode");
const { spawn } = require("child_process");
let server;

function activate(context) {
    const executable = vscode.workspace.getConfiguration("rutter").get("executable", "rut");
    const output = vscode.window.createOutputChannel("Rutter");
    const diagnostics = vscode.languages.createDiagnosticCollection("rutter");
    const child = spawn(executable, ["lsp"], { stdio: ["pipe", "pipe", "pipe"] });
    server = child;
    const pending = new Map();
    let nextId = 1, buffer = Buffer.alloc(0), ready = false;
    const opened = new Set();
    function send(message) {
        const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", ...message }), "utf8");
        child.stdin.write(Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]));
    }
    function request(method, params) {
        const id = nextId++;
        return new Promise((resolve, reject) => {
            pending.set(id, { resolve, reject });
            send({ id, method, params });
        });
    }
    function notify(method, params) { send({ method, params }); }
    function open(doc) {
        if (!ready || doc.languageId !== "rutter" || opened.has(doc.uri.toString())) return;
        opened.add(doc.uri.toString());
        notify("textDocument/didOpen", { textDocument: {
            uri: doc.uri.toString(), languageId: "rutter", version: doc.version, text: doc.getText()
        }});
    }
    child.on("error", e => output.appendLine(String(e)));
    child.stderr.on("data", data => output.append(data.toString()));
    child.stdout.on("data", data => {
        buffer = Buffer.concat([buffer, data]);
        while (true) {
            const headerEnd = buffer.indexOf("\r\n\r\n");
            if (headerEnd < 0) break;
            const match = /Content-Length:\s*(\d+)/i.exec(buffer.subarray(0, headerEnd).toString());
            if (!match) { output.appendLine("Invalid LSP header"); break; }
            const length = Number(match[1]), start = headerEnd + 4;
            if (buffer.length < start + length) break;
            let message;
            try { message = JSON.parse(buffer.subarray(start, start + length).toString("utf8")); }
            catch (e) { output.appendLine(String(e)); break; }
            buffer = buffer.subarray(start + length);
            if (message.id !== undefined && pending.has(message.id)) {
                const p = pending.get(message.id); pending.delete(message.id);
                if (message.error) p.reject(message.error); else p.resolve(message.result);
            } else if (message.method === "textDocument/publishDiagnostics") {
                const uri = vscode.Uri.parse(message.params.uri);
                diagnostics.set(uri, message.params.diagnostics.map(d => new vscode.Diagnostic(
                    new vscode.Range(d.range.start.line, d.range.start.character, d.range.end.line, d.range.end.character),
                    d.message, vscode.DiagnosticSeverity.Error
                )));
            }
        }
    });
    child.on("exit", () => {
        ready = false;
        for (const p of pending.values()) p.reject(new Error("Rutter server exited"));
        pending.clear();
    });
    request("initialize", { capabilities: {} }).then(() => {
        ready = true; notify("initialized", {});
        vscode.workspace.textDocuments.forEach(open);
    }).catch(e => output.appendLine(String(e)));
    context.subscriptions.push(output, diagnostics,
        vscode.workspace.onDidOpenTextDocument(open),
        vscode.workspace.onDidChangeTextDocument(e => {
            if (ready && opened.has(e.document.uri.toString())) notify("textDocument/didChange", {
                textDocument: { uri: e.document.uri.toString(), version: e.document.version },
                contentChanges: [{ text: e.document.getText() }]
            });
        }),
        vscode.workspace.onDidCloseTextDocument(doc => {
            if (ready && opened.delete(doc.uri.toString())) notify("textDocument/didClose", {
                textDocument: { uri: doc.uri.toString() }
            });
        }),
        vscode.languages.registerCompletionItemProvider("rutter", {
            async provideCompletionItems(doc) {
                if (!ready) return [];
                const result = await request("textDocument/completion", { textDocument: { uri: doc.uri.toString() } });
                return (result?.items || []).map(i => new vscode.CompletionItem(i.label));
            }
        }),
        vscode.languages.registerDefinitionProvider("rutter", {
            async provideDefinition(doc, pos) {
                if (!ready) return null;
                const result = await request("textDocument/definition", {
                    textDocument: { uri: doc.uri.toString() }, position: { line: pos.line, character: pos.character }
                });
                if (!result) return null;
                const r = result.range;
                return new vscode.Location(vscode.Uri.parse(result.uri),
                    new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character));
            }
        }),
        { dispose() { child.kill(); } }
    );
}
function deactivate() { if (server) server.kill(); }
module.exports = { activate, deactivate };
