import { Button, HStack, Text, VStack } from '@astryxdesign/core';
import { useState } from 'react';
import { dispatchCoreCommand, pickDirectory } from '../services/coreBridge';

interface Props {
  source?: string | null;
  disabled: boolean;
  onSource: (path: string | null) => Promise<boolean>;
  onClose: () => void;
}

export function SaveBackup({ source, disabled, onSource, onClose }: Props) {
  const name = source?.split(/[\\/]/).filter(Boolean).at(-1);
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  async function run(action: 'choose' | 'clear' | 'request_save_backup' | 'open_save_backups') {
    if (disabled || busy) return;
    setBusy(true);
    setNotice('');
    try {
      if (action === 'choose' || action === 'clear') {
        const path = action === 'choose' ? await pickDirectory() : null;
        if (!path && action === 'choose') return;
        if (!await onSource(path)) setNotice('保存失败，请选择具体的本机存档目录，避开系统目录、敏感目录和链接。');
      } else {
        await dispatchCoreCommand({ cmd: action });
        if (action === 'request_save_backup') onClose();
      }
    } catch (error) {
      setNotice(typeof error === 'string' ? error : '操作失败，请检查目录是否可用。');
    } finally {
      setBusy(false);
    }
  }

  return (
    <VStack gap={2}>
      <Text>存档备份</Text>
      <Text size="sm" wordBreak="break-all">{source ? '来源 · ' + name + '（' + source + '）' : '请先选择单个游戏的存档目录'}</Text>
      <Text size="xsm" color="secondary">请核对来源，尽量等游戏保存结束后再备份。仅复制到本机，不会自动回档。复制中按 F9 取消。</Text>
      <HStack gap={2} wrap="wrap">
        <Button size="sm" label={source ? '修改来源' : '选择目录'} isDisabled={disabled || busy} clickAction={() => run('choose')} />
        <Button size="sm" label="清除来源" variant="ghost" isDisabled={disabled || busy || !source} clickAction={() => run('clear')} />
        <Button size="sm" label="申请备份" isDisabled={disabled || busy || !source} clickAction={() => run('request_save_backup')} />
        <Button size="sm" label="打开备份目录" variant="ghost" isDisabled={disabled || busy} clickAction={() => run('open_save_backups')} />
      </HStack>
      {notice && <Text size="sm">{notice}</Text>}
    </VStack>
  );
}
