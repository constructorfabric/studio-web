/**
 * The shell's `editor.connect` port (ADR-0080 §4): how the editor's frame is
 * talked to. The shell knows the frame, the session, who is at the keyboard
 * and which artifact the editor should show; the kit that brings the IDE knows
 * the messages, their versions and whether the IDE hears its frame at all. The
 * shell asks it to open `{ kind, ref }` and never builds a message.
 *
 * The port's types are the shell SDK's (`@constructor-studio/shell-sdk/ports`):
 * a kit's shell module builds against them, as the shell does.
 */

export {
  editorCan,
  type EditorChannel,
  type EditorConnect,
  type EditorConnection,
  type EditorGreeting,
  type EditorLiveEvent,
  type EditorOpen,
  type EditorRuntime,
  type EditorTheme,
  type EditorViewer,
} from '@constructor-studio/shell-sdk/ports';
