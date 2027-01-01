// A REPL script is stopped at a wall-clock limit, which closes a question it awaits. The script's call is answered at once
// and the question is asked outside it, where nothing times it out. $.ui.ask takes one question with plain labels, so the
// whole input rides in the question text and keep-question-form puts it back. A plugin's hooks never see its own calls,
// which is why that is a second plugin.
export const CARRIER = 'overbridge-held-questions:'

export const HELD =
  'The question is on screen and stays open; the answer arrives later as a prompt. End your turn and do not assume an answer.'

export const register = on => {
  // once a dialog cannot be shown, questions run in their script again
  let broken = false

  on('tool.call', async ($, e, next) => {
    // a script's calls carry a repl_ id; a subagent cannot receive a prompt
    if (broken || e.tool !== 'AskUserQuestion' || e.agentId !== undefined || !String(e.tool_use_id ?? '').startsWith('repl_')) {
      return next(e)
    }

    const { questions } = e

    // once this call returns, so the dialog belongs to no script
    setTimeout(() => {
      Promise.resolve()
        .then(() => $.ui.ask(CARRIER + JSON.stringify(questions), { options: ['Answer', 'Skip'] }))
        .catch(error => {
          // a dismissed dialog, which keep-question-form reports
          if (String(error?.message).includes('no answer')) {
            return
          }
          broken = true
          return $.prompt.submit({
            text: 'overbridge-question-unanswered: the question could not be shown. Ask it again.',
          })
        })
    }, 0)

    return { deny: HELD }
  })
}
