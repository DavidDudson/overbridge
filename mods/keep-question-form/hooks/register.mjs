// The other half of keep-question: see there. Its carrier is shared by text, as mods cannot import each other.
export const CARRIER = 'overbridge-held-questions:'

// ob-hook reads this prompt, and the call id after it, as a question nobody answered
export const UNANSWERED = 'overbridge-question-unanswered'

const picked = value => (Array.isArray(value) ? value.join(', ') : String(value))

export const report = (questions, ran, id) => {
  const answers = ran?.result?.answers ?? {}
  const notes = ran?.result?.annotations ?? {}
  const closed =
    ran?.deny !== undefined ||
    ran?.isError === true ||
    ran?.result?.afkTimeoutMs !== undefined ||
    Object.keys(answers).length === 0

  if (closed) {
    const why = ran?.deny ?? ''
    return [`${UNANSWERED} ${id}: your question closed without an answer. Do not assume one; ask again when the work needs it.`, why]
      .filter(Boolean)
      .join('\n')
  }

  const lines = questions.map(({ question }) => {
    const note = notes[question]?.notes
    const answer = question in answers ? picked(answers[question]) : '(not answered)'
    return `- ${question}\n  ${answer}${note ? `\n  note: ${note}` : ''}`
  })

  return ['Answers to your question:', ...lines].join('\n')
}

export const register = on => {
  on('tool.call', async ($, e, next) => {
    const carried = e.tool === 'AskUserQuestion' ? e.questions?.[0]?.question : undefined

    if (!carried?.startsWith(CARRIER)) {
      return next(e)
    }

    const questions = JSON.parse(carried.slice(CARRIER.length))
    let ran

    try {
      ran = await next({ ...e, questions })
      return ran
    } finally {
      const text = report(questions, ran, e.tool_use_id)
      // not awaited: a submit from inside this hook would wait on the call it is holding
      setTimeout(() => $.prompt.submit({ text }), 0)
    }
  })
}
