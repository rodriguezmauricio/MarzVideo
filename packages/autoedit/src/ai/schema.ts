/** JSON Schema of `AiResult`, given to `claude -p --json-schema`. */
export const RESULT_SCHEMA = {
  type: "object",
  additionalProperties: false,
  required: ["mistakes", "contextFillers", "zooms", "keeps", "minSilenceSec"],
  properties: {
    mistakes: {
      type: "array",
      description: "Word ranges to cut: false starts, restarted sentences, repeated takes. Keep the last good try.",
      items: {
        type: "object",
        additionalProperties: false,
        required: ["fromWordId", "toWordId", "why"],
        properties: {
          fromWordId: { type: "string" },
          toWordId: { type: "string" },
          why: { type: "string", description: "A few words in the speaker's language, e.g. restarted sentence, off topic." },
        },
      },
    },
    contextFillers: {
      type: "array",
      description: "Ids of single words that are filler here and carry no meaning.",
      items: { type: "string" },
    },
    zooms: {
      type: "array",
      description: "Zoom candidates to use, each spanning the words that talk about that spot on screen.",
      items: {
        type: "object",
        additionalProperties: false,
        required: ["candidateId", "fromWordId", "toWordId"],
        properties: {
          candidateId: { type: "string" },
          fromWordId: { type: "string" },
          toWordId: { type: "string" },
        },
      },
    },
    keeps: {
      type: "array",
      description: "Word ranges the editor's notes ask to keep whole, pauses included. Empty when the notes ask for none.",
      items: {
        type: "object",
        additionalProperties: false,
        required: ["fromWordId", "toWordId", "why"],
        properties: {
          fromWordId: { type: "string" },
          toWordId: { type: "string" },
          why: { type: "string", description: "Which note this follows, in a few words." },
        },
      },
    },
    minSilenceSec: {
      anyOf: [{ type: "number" }, { type: "null" }],
      description: "Shortest pause to cut in seconds, only when the editor's notes name one; otherwise null.",
    },
  },
} as const;
