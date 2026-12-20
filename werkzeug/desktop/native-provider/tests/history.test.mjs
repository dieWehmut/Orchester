import test from 'node:test';
import assert from 'node:assert/strict';
import { messages as project, replay } from '../history.mjs';

function messages(turns) {
  return project(turns.map(t => ({ ...t, items: [
    ...(t.developerMessage ? [{type:'developerMessage', ...t.developerMessage}] : []),
    {type:'userMessage', ...t.userMessage},
    ...(t.agentMessage ? [{type:'agentMessage', ...t.agentMessage}] : [])
  ] })));
}
const turn = ({
  id,
  status = 'completed',
  startedAt = 0,
  user = 'u',
  agent = 'a',
  phase = 'final_answer',
  ...rest
}) => ({
  id,
  status,
  startedAt,
  userMessage: { content: [{ type: 'text', text: user }] },
  agentMessage: agent == null ? null : { text: agent, phase },
  ...rest,
});

test('messages includes only visible completed text', () => {
  const out = messages([
    {
      id: 't1',
      status: 'completed',
      startedAt: 1,
      userMessage: {
        content: [
          { type: 'text', text: 'real question' },
          { type: 'tool_result', text: 'TOOL_RESULT' },
          { type: 'image', text: 'RAW_ENV' },
        ],
      },
      agentMessage: {
        text: 'final answer',
        phase: 'final_answer',
        toolCalls: [{ name: 'shell', arguments: 'TOOL_CALL' }],
        reasoning: 'REASONING_TEXT',
      },
      developerMessage: { text: 'DEVELOPER_TEXT' },
      environment: 'RAW_ENVIRONMENT',
    },
    turn({ id: 't2', startedAt: 2, user: 'u2', agent: 'COMMENTARY', phase: 'commentary' }),
    turn({ id: 't3', startedAt: 3, user: 'u3', agent: 'REASONING', phase: 'reasoning' }),
    turn({ id: 't4', startedAt: 4, user: 'u4', agent: 'TOOL', phase: 'tool' }),
    turn({ id: 't5', startedAt: 5, user: 'u5', agent: null }),
    turn({ id: 't6', startedAt: 6, user: 'u6', agent: 'a6', phase: null }),
    turn({ id: 't7', startedAt: 7, status: 'failed', user: 'incomplete', agent: 'nope' }),
  ]);

  assert.deepEqual(out, [
    { role: 'user', content: 'real question' },
    { role: 'assistant', content: 'final answer' },
    { role: 'user', content: 'u2' },
    { role: 'user', content: 'u3' },
    { role: 'user', content: 'u4' },
    { role: 'user', content: 'u5' },
    { role: 'user', content: 'u6' },
    { role: 'assistant', content: 'a6' },
  ]);

  for (const item of out) {
    assert.deepEqual(Object.keys(item).sort(), ['content', 'role']);
    assert.equal(typeof item.content, 'string');
    assert.doesNotMatch(item.content, /TOOL|REASONING|DEVELOPER|COMMENTARY|RAW_ENV|incomplete|nope/);
  }
});

test('messages caps content at 4000 chars and preserves Unicode', () => {
  const long = 'x'.repeat(4500);
  const unicode = '你好，世界 👋🏽 café — 𐍈';
  const out = messages([
    turn({ id: 't1', startedAt: 1, user: unicode, agent: long }),
    turn({ id: 't2', startedAt: 2, user: long, agent: unicode }),
  ]);

  assert.deepEqual(out, [
    { role: 'user', content: unicode },
    { role: 'assistant', content: long.slice(0, 4000) },
    { role: 'user', content: long.slice(0, 4000) },
    { role: 'assistant', content: unicode },
  ]);
});

test('messages returns exactly the last 12 visible messages in ascending order', () => {
  const turns = Array.from({ length: 8 }, (_, i) =>
    turn({ id: `t${i}`, startedAt: i, user: `u${i}`, agent: `a${i}` })
  );
  turns.splice(3, 0, turn({ id: 'x', status: 'running', startedAt: 99, user: 'bad', agent: 'bad' }));

  const out = messages(turns);
  assert.equal(out.length, 12);
  assert.deepEqual(out.map((m) => `${m.role}:${m.content}`), [
    'user:u2', 'assistant:a2',
    'user:u3', 'assistant:a3',
    'user:u4', 'assistant:a4',
    'user:u5', 'assistant:a5',
    'user:u6', 'assistant:a6',
    'user:u7', 'assistant:a7',
  ]);

  const six = Array.from({ length: 6 }, (_, i) =>
    turn({ id: `s${i}`, startedAt: i, user: `u${i}`, agent: `a${i}` })
  );
  assert.equal(messages(six).length, 12);
});

test('replay merges duplicates by id and orders by startedAt', () => {
  const turns = [
    turn({ id: 'b', startedAt: 20, user: 'ub', agent: 'ab' }),
    turn({ id: 'a', startedAt: 10, user: 'ua', agent: 'aa' }),
    turn({ id: 'c', startedAt: 30, user: 'uc', agent: 'ac' }),
  ];
  const extras = [
    turn({ id: 'c', startedAt: 30, user: 'uc', agent: 'ac' }),
    turn({ id: 'd', startedAt: 15, user: 'ud', agent: 'ad' }),
    turn({ id: 'a', startedAt: 10, user: 'ua', agent: 'aa' }),
  ];

  const asc = replay(turns, extras);
  assert.deepEqual(asc.map((t) => t.id), ['a', 'd', 'b', 'c']);
  assert.equal(new Set(asc.map((t) => t.id)).size, asc.length);

  const desc = replay(turns, extras, true);
  assert.deepEqual(desc.map((t) => t.id), ['c', 'b', 'd', 'a']);
});
