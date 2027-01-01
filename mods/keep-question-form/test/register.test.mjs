import assert from 'node:assert/strict'
import { test } from 'node:test'
import { CARRIER, register, report } from '../hooks/register.mjs'

const questions = [{ question: 'Red or blue?' }, { question: 'Which sizes?' }]

test('restores the dialog and sends every answer back', async () => {
  let run
  register((_, handler) => (run = handler))
  const sent = []
  const $ = { prompt: { submit: ({ text }) => sent.push(text) } }
  const e = { tool: 'AskUserQuestion', questions: [{ question: CARRIER + JSON.stringify(questions) }] }
  const ran = { result: { answers: { 'Red or blue?': 'Blue', 'Which sizes?': ['S', 'L'] } } }

  assert.equal(
    await run($, e, async asked => {
      assert.deepEqual(asked.questions, questions)
      return ran
    }),
    ran,
  )
  await new Promise(done => setTimeout(done, 0))
  assert.deepEqual(sent, ['Answers to your question:\n- Red or blue?\n  Blue\n- Which sizes?\n  S, L'])
})

for (const [name, ran] of [
  ['dismissed', { isError: true }],
  ['refused', { deny: 'not now' }],
  ['thrown', undefined],
  ['empty', { result: { answers: {} } }],
  ['partly answered, timed out', { result: { answers: { 'Red or blue?': 'Red' }, afkTimeoutMs: 60000 } }],
]) {
  test(`reports a ${name} question as unanswered`, () => {
    assert.match(report(questions, ran, 'toolu_plugin_1'), /^overbridge-question-unanswered toolu_plugin_1: /)
  })
}
