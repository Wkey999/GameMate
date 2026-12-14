import { Button, Text, TextInput, VStack } from '@astryxdesign/core';
import { useState } from 'react';
import { dispatchCoreCommand, selectOfflineGame } from '../services/coreBridge';

// Session only. Never derive the public game name from the selected path.
let selection: { executable: string; name: string } | null = null;

export function OfflineGameBinding({ paused }: { paused: boolean }) {
  const [path, setPath] = useState(selection?.executable ?? '');
  const [name, setName] = useState(selection?.name ?? '');
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState(selection ? '已绑定 ' + selection.name : '');

  async function pick() {
    setBusy(true);
    try {
      const file = await selectOfflineGame();
      if (file) {
        setPath(file);
        if (file !== path) setName('');
        setMessage('请核对主程序和公开游戏名，再确认绑定。');
      }
    } catch {
      setMessage('无法选择游戏程序。');
    } finally {
      setBusy(false);
    }
  }

  async function bind(clear: boolean) {
    setBusy(true);
    try {
      const next = clear ? null : { executable: path, name: name.trim() };
      await dispatchCoreCommand({
        cmd: 'bind_offline_game',
        payload: next ?? { executable: null, name: '' },
      });
      selection = next;
      setMessage(next ? '已绑定 ' + next.name + '，切回游戏后按 F8 提问。' : '已取消手动绑定。');
      if (!next) {
        setPath('');
        setName('');
      }
    } catch (error) {
      setMessage(typeof error === 'string' ? error : '绑定未更新，请检查游戏主程序。');
    } finally {
      setBusy(false);
    }
  }

  return (
    <VStack gap={2}>
      <Text>其他单机游戏 · 手动绑定仅本次运行有效</Text>
      <Text size="sm">进入单机游戏后，GameMate 会尝试识别 Steam、Epic、WeGame 和 Xbox（含 PC Game Pass）游戏。没认出时，请手选游戏本体，勿选启动器或联机游戏。</Text>
      <Text size="sm">在游戏前台按 F8 说「看一下屏幕」会向视觉模型发送一帧，查攻略会使用游戏名。</Text>
      <Button label={path ? '更换游戏主程序' : '选择单机游戏程序 (.exe)'} onClick={pick} isDisabled={busy || paused} />
      {path && <>
        <Text size="sm" wordBreak="break-all">{path}</Text>
        <TextInput label="公开游戏名" value={name} onChange={setName} isDisabled={busy || paused} />
        <Button label="确认绑定单机游戏" onClick={() => bind(false)} isDisabled={busy || paused || !name.trim()} />
      </>}
      {selection && <Button label="取消手动绑定" onClick={() => bind(true)} isDisabled={busy} />}
      {message && <Text size="sm">{message}</Text>}
    </VStack>
  );
}
