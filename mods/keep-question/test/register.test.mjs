import assert from 'node:assert/strict'
import { test } from 'node:test'
import { CARRIER, HELD, register } from '../hooks/register.mjs'
import { CARRIER as FORM_CARRIER } from '../../keep-question-form/hooks/register.mjs'

const hook = () => {
  let run
  register((_, handler) => (run = handler))
  return run
}

const questions = [{ question: 'Red or blue?', options: [] }]
const call = extra => ({ tool: 'AskUserQuestion', tool_use_id: 'repl_1', questions, ...extra })

test("holds a script's question outside the script", async () => {
  const asked = []
  const $ = { ui: { ask: async text => asked.push(text) } }

  assert.deepEqual(await hook()($, call(), () => assert.fail('ran in the script')), { deny: HELD })
  await new Promise(done => setTimeout(done, 0))
  assert.deepEqual(asked, [`${FORM_CARRIER}[{"question":"Red or blue?","options":[]}]`])
  assert.equal(CARRIER, FORM_CARRIER)
})

test('a dialog that cannot be shown is reported, and later questions run in their script', async () => {
  const run = hook()
  const sent = []
  const $ = {
    ui: { ask: async () => Promise.reject(new Error('unsupported')) },
    prompt: { submit: ({ text }) => sent.push(text) },
  }

  await run($, call(), () => assert.fail('ran in the script'))
  await new Promise(done => setTimeout(done, 0))

  assert.match(sent.join(), /^overbridge-question-unanswered: /)
  assert.equal(await run($, call(), () => 'ran'), 'ran')
})

for (const [name, extra] of [
  ['a direct call', { tool_use_id: 'toolu_1' }],
  ["a subagent's call", { agentId: 'a1' }],
  ['another tool', { tool: 'Bash' }],
]) {
  test(`lets ${name} run`, async () => {
    assert.equal(await hook()({}, call(extra), () => 'ran'), 'ran')
  })
}
