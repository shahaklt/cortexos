import { EditorState } from '@codemirror/state';
import { EditorView, drawSelection, keymap, lineNumbers } from '@codemirror/view';
import { defaultKeymap, history, historyKeymap } from '@codemirror/commands';
import { markdown } from '@codemirror/lang-markdown';
import { defaultHighlightStyle, syntaxHighlighting } from '@codemirror/language';

new QWebChannel(qt.webChannelTransport, ({ objects }) => {
  const bridge = objects.noteBridge;
  const theme = EditorView.theme({
    '&': { height: '100%', backgroundColor: '#141822', color: '#dce5f1' },
    '.cm-content': { padding: '12px 0', caretColor: '#8ce8d2' },
    '.cm-gutters': { backgroundColor: '#191f2b', color: '#a0aac0', border: 'none' },
  }, { dark: true });
  const editor = new EditorView({
    parent: document.getElementById('editor'),
    state: state(''),
  });

  function state(text) {
    return EditorState.create({
      doc: text,
      extensions: [
        theme, markdown(), history(), lineNumbers(), drawSelection(),
        syntaxHighlighting(defaultHighlightStyle), EditorView.lineWrapping,
        keymap.of([
          { key: 'Mod-s', run: () => { bridge.save(editor.state.doc.toString()); return true; } },
          { key: 'Enter', run: () => {
            if (!bridge.firstTarget) return false;
            bridge.complete(bridge.firstTarget);
            return true;
          } },
          ...defaultKeymap, ...historyKeymap,
        ]),
        EditorView.updateListener.of(update => {
          if (update.docChanged || update.selectionSet) {
            const cursor = update.state.selection.main.head;
            const before = update.state.doc.sliceString(Math.max(0, cursor - 102), cursor);
            bridge.selectionChanged(before, cursor);
          }
        }),
      ],
    });
  }

  bridge.openDraft.connect(text => {
    editor.setState(state(text));
    editor.focus();
  });
  bridge.requestDraft.connect(() => bridge.save(editor.state.doc.toString()));
  bridge.insertTarget.connect((from, to, target) => {
    if (editor.state.selection.main.head !== to || from < 0 || from > to) return;
    const text = '[[' + target + ']]';
    editor.dispatch({ changes: { from, to, insert: text }, selection: { anchor: from + text.length } });
    editor.focus();
  });
  bridge.ready();
});
