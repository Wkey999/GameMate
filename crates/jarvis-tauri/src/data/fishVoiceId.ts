const MODEL_ID = /^[0-9a-f]{32}$/i;

export function parseFishVoiceId(value: string): string | undefined {
  const trimmed = value.trim();
  if (MODEL_ID.test(trimmed)) return trimmed.toLowerCase();

  // Fish uses /m/<id> and /app/m/<id>, optionally with a language prefix.
  const match = /^https:\/\/(?:www\.)?fish\.audio\/(?:[\w-]+\/)?(?:app\/)?m\/([0-9a-f]{32})\/?(?:[?#].*)?$/i.exec(trimmed);
  return match?.[1].toLowerCase();
}
