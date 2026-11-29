import { Button, Dialog, DialogHeader, HStack, Text, TextInput, VStack } from '@astryxdesign/core';
import { useRef, useState } from 'react';
import { parseFishVoiceId } from '../data/fishVoiceId';
import { openFishVoiceLibrary, type CompanionArtwork } from '../services/coreBridge';
import type { CustomCompanion } from '../types/protocol';

const MAX_FILE_BYTES = 12 * 1024 * 1024;

async function prepareImage(file: File, kind: keyof CompanionArtwork) {
  if (!['image/png', 'image/jpeg', 'image/webp'].includes(file.type) || file.size > MAX_FILE_BYTES) {
    throw new Error('请选择 12 MB 以下的 PNG、JPG 或 WebP 图片。');
  }
  const bitmap = await createImageBitmap(file);
  try {
    const pixel = kind === 'avatar';
    const edge = pixel ? 256 : 1400;
    const scale = Math.min(1, edge / Math.max(bitmap.width, bitmap.height));
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('无法预览图片，请重新打开应用。');
    ctx.imageSmoothingEnabled = !pixel;
    ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL(pixel ? 'image/png' : 'image/webp', 0.9);
  } finally {
    bitmap.close();
  }
}

function ArtworkField({
  kind, source, disabled, onPick,
}: {
  kind: keyof CompanionArtwork;
  source?: string;
  disabled: boolean;
  onPick: (file: File) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const label = kind === 'portrait' ? '立绘' : '像素头像';
  return (
    <HStack className="gm-companion-art-field" align="center" justify="between" gap={3}>
      <HStack align="center" gap={2}>
        {source && <img src={source} alt={label} className={`gm-companion-art-preview is-${kind}`} />}
        <VStack gap={0.5}>
          <Text weight="medium" size="sm">{label}</Text>
          <Text type="supporting" size="xsm">{source ? '已选择' : 'PNG、JPG 或 WebP'}</Text>
        </VStack>
      </HStack>
      <input
        ref={input}
        type="file"
        accept="image/png,image/jpeg,image/webp"
        hidden
        onChange={(event) => {
          const file = event.target.files?.[0];
          event.target.value = '';
          if (file) onPick(file);
        }}
      />
      <Button size="sm" label={`${source ? '更换' : '选择'}${label}`} isDisabled={disabled} onClick={() => input.current?.click()} />
    </HStack>
  );
}

interface Props {
  saved?: CustomCompanion;
  savedArtwork?: CompanionArtwork;
  onClose: () => void;
  onSave: (name: string, voiceId: string, artwork: CompanionArtwork) => Promise<void>;
}

export function CustomCompanionDialog({ saved, savedArtwork, onClose, onSave }: Props) {
  const [name, setName] = useState(saved?.name ?? '');
  const [voice, setVoice] = useState(saved?.fish_voice_id ?? '');
  const [edits, setEdits] = useState<Partial<CompanionArtwork>>({});
  const [reading, setReading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const portrait = edits.portrait ?? savedArtwork?.portrait;
  const avatar = edits.avatar ?? savedArtwork?.avatar;
  const busy = reading || saving;
  const close = () => { if (!busy) onClose(); };

  async function selectImage(kind: keyof CompanionArtwork, file: File) {
    setReading(true);
    setError('');
    try {
      const source = await prepareImage(file, kind);
      setEdits((previous) => ({ ...previous, [kind]: source }));
    } catch (err) {
      setError(err instanceof DOMException ? '无法读取这张图片，请换一张。' : (err as Error).message);
    } finally {
      setReading(false);
    }
  }

  async function save() {
    const trimmedName = name.trim();
    const voiceId = parseFishVoiceId(voice);
    if (!trimmedName || [...trimmedName].length > 24) {
      setError('请填写 1 到 24 个字符的搭档名字。');
    } else if (!portrait || !avatar) {
      setError('请分别选择立绘和像素头像。');
    } else if (!voiceId) {
      setError('请粘贴 Fish Audio 的音色页面链接，或输入 32 位音色 ID。');
    } else {
      setError('');
      setSaving(true);
      try {
        await onSave(trimmedName, voiceId, { portrait, avatar });
        onClose();
      } catch (err) {
        setError(typeof err === 'string' ? err : '保存失败，请重试。');
      } finally {
        setSaving(false);
      }
    }
  }

  return (
    <Dialog
      isOpen
      onOpenChange={close}
      purpose="form"
      width={480}
      maxHeight="90dvh"
      padding={4}
      className="gm-custom-companion-dialog"
    >
      <DialogHeader title="自定义搭档" onOpenChange={close} />
      <VStack paddingBlockStart={3} gap={3} isScrollable>
        <TextInput label="搭档名字" value={name} onChange={setName} isRequired isDisabled={busy} />
        <VStack gap={2}>
          <ArtworkField kind="portrait" source={portrait} disabled={busy} onPick={(file) => void selectImage('portrait', file)} />
          <ArtworkField kind="avatar" source={avatar} disabled={busy} onPick={(file) => void selectImage('avatar', file)} />
        </VStack>
        <VStack gap={2}>
          <TextInput
            label="Fish 音色"
            value={voice}
            onChange={setVoice}
            placeholder="粘贴音色页面链接或音色 ID"
            isRequired
            isDisabled={busy}
          />
          <HStack align="center" gap={2} wrap="wrap">
            <Button
              label="打开 Fish 音色库 ↗"
              size="sm"
              variant="secondary"
              onClick={() => {
                void openFishVoiceLibrary().catch(() => setError('无法打开 Fish Audio 音色库。'));
              }}
            />
            <Text type="supporting" size="xsm">沿用「模型与语音」里的 Fish API Key</Text>
          </HStack>
        </VStack>
        {error && <Text role="alert" size="sm">{error}</Text>}
        <HStack justify="end" gap={2}>
          <Button label="取消" isDisabled={busy} onClick={close} />
          <Button label="保存并出战" variant="primary" isLoading={saving} isDisabled={reading} clickAction={save} />
        </HStack>
      </VStack>
    </Dialog>
  );
}
