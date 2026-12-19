// Real ACP transport, in-memory turns. No credentials, model calls or tools.
import { serveAcp } from '@tanstack/ai-acp/agent'
import { EventType, INTERRUPT_PAYLOAD_METADATA_KEY } from '@tanstack/ai'

const harness = { name: 'local-test' }
const previous = { threadId: 'earlier', harness: harness.name, title: 'Earlier work', updatedAt: 0 }
const interrupts = [
  { id: 'approval', reason: 'tool_call', toolCallId: 'build', message: 'Run a build?' },
  { id: 'question', reason: 'form', message: 'Choose a build tag',
    responseSchema: { type: 'object', properties: {
      tag: { type: 'string', minLength: 1 },
      verify: { type: 'boolean' },
      targets: { type: 'array', items: { type: 'string', enum: ['dev', 'prod'] }, minItems: 1 },
    }, required: ['tag', 'verify', 'targets'] },
    metadata: { 'tanstack:interruptBinding': { v: 1, kind: 'generic', interruptId: 'question' } } },
  { id: 'sign-in', reason: 'auth_required', message: 'Connect',
    metadata: { [INTERRUPT_PAYLOAD_METADATA_KEY]: { request: { connector: 'test', url: 'https://example.invalid/connect' } } } },
]
const host = {
  sessions: {
    list: async () => ({ entries: [previous], truncated: false }),
    get: async ({ threadId }) => threadId === previous.threadId ? previous : undefined,
  },
  async open(_, { threadId }) {
    let confirmation
    function turn(text, waits) {
      return {
        id: text,
        async *stream() {
          yield { type: EventType.TEXT_MESSAGE_CONTENT, messageId: text, delta: text }
        },
        then: (yes, no) => Promise.resolve({ interrupts: waits }).then(yes, no),
        status: () => 'completed',
      }
    }
    return {
      close: async () => {},
      snapshot: () => ({ pendingWaits: [] }),
      waitForRun: async () => undefined,
      send: () => turn('hello', interrupts),
      resolve: async ({ resume }) => {
        confirmation = JSON.stringify([threadId, ...resume])
        return { status: 'accepted', operationId: 'done' }
      },
      operation: () => turn(confirmation, []),
    }
  },
}
serveAcp({ host, harness })
