import { useEffect, useRef, useState } from 'react';
import { Button, Card, Heading, HStack, ProgressBar, Text, VStack } from '@astryxdesign/core';
import { dispatchCoreCommand, subscribeCoreEvents } from '../services/coreBridge';
import type { MicCheck, SnapshotStatus } from '../types/protocol';

type Phase = MicCheck['phase'] | 'idle' | 'opening' | 'busy' | 'timeout';
const tips: Record<Phase, string> = {
  idle: '点击后请说「你听得到我说话吗」，说完停顿两秒。仅在本机检测，不发送到聊天。',
  opening: '正在连接 Windows 默认通信麦克风…',
  listening: '现在请说「你听得到我说话吗」。',
  speaking: '已触发收音。说完请安静两秒，等待自动断句。',
  recognizing: '已收完一句，正在用本地语音识别核对试麦词…',
  passed: '试麦通过，收音、自动断句和本地识别都正常。未测试扬声器或云端服务。',
  mismatch: '已识别到文字，但和试麦词不一致。靠近麦克风，再说一次「你听得到我说话吗」。',
  cloud_skipped: '收音和自动断句正常。当前仅用云端识别，自检没有上传录音，未验证云端。',
  missing_model: '收音和断句正常。本地识别组件尚未就绪，请在启动准备报告里检查模型和组件。',
  unavailable: '无法读取麦克风。请检查 Windows 麦克风权限、默认通信设备和耳机连接，然后重试。',
  silent: '没收到声音。请检查耳机静音键和 Windows 默认通信麦克风，换设备后重新检测。',
  weak: '有输入，但没触发自动收音。请调高麦克风输入音量，或在伴随主台尝试按键说话。',
  noise: '检测到声音，但没收到完整的一句。请暂停外放，降低底噪，说完停顿两秒再试。',
  asr_failed: '收音正常，本地识别没有返回文字。请检查语音识别组件，再试一次。',
  cancelled: '检测已取消。可随时重新试麦。',
  busy: '检测暂时不可用。请先停止语音伴随，或等上一次检测结束再试。',
  timeout: '未及时收到检测结果，请检查麦克风连接和本地语音组件后重试。',
};

function cancel(id: string) {
  void dispatchCoreCommand({ cmd: 'cancel_mic_check', payload: { request_id: id } }).catch(() => {});
}

export function MicrophoneCheck({ onResult, status, desktop, openModels }: {
  onResult?: (phase: Phase) => void;
  status: SnapshotStatus; desktop: boolean; openModels: () => void;
}) {
  const [phase, setPhase] = useState<Phase>('idle');
  const [result, setResult] = useState<MicCheck>();
  const [soundHint, setSoundHint] = useState('');
  const current = useRef<string | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const unsubscribe = useRef<(() => void) | undefined>(undefined);
  const pvp = typeof status.game_status === 'object' && 'paused_for_pvp' in status.game_status;
  const active = ['opening', 'listening', 'speaking', 'recognizing'].includes(phase);
  const config = status.audio_config;
  const protectedChat = status.coop_voice_active && config.auto_protect_coop_voice;
  const wake = (protectedChat || config.mode === 'wake_name_only') && config.wake_name.trim();
  const ptt = config.mode === 'push_to_talk';

  function finish(stop: boolean) {
    const id = current.current;
    current.current = null;
    window.clearTimeout(timer.current);
    unsubscribe.current?.();
    unsubscribe.current = undefined;
    if (stop && id) cancel(id);
  }
  useEffect(() => () => finish(true), []);
  useEffect(() => {
    if ((pvp || status.running) && current.current) {
      finish(true);
      setPhase('cancelled');
    }
  }, [pvp, status.running]);

  async function start() {
    if (current.current || !desktop || status.running || pvp) return;
    const id = crypto.randomUUID();
    setSoundHint('');
    current.current = id;
    setResult(undefined);
    setPhase('opening');
    timer.current = window.setTimeout(() => {
      if (current.current !== id) return;
      finish(true);
      setPhase('timeout');
    }, 35000);
    try {
      const off = await subscribeCoreEvents((ev) => {
        if (ev.event !== 'mic_check' || ev.payload.request_id !== id || current.current !== id) return;
        setResult(ev.payload);
        setPhase(ev.payload.phase);
        if (!['listening', 'speaking', 'recognizing'].includes(ev.payload.phase)) finish(false);
      });
      if (current.current !== id) { off(); return; }
      unsubscribe.current = off;
      await dispatchCoreCommand({ cmd: 'start_mic_check', payload: { request_id: id } });
    } catch (error) {
      if (current.current !== id) return;
      finish(true);
      setPhase(String(error).includes('mic_check_busy') ? 'busy' : 'unavailable');
    }
  }

  useEffect(() => {
    if (phase !== 'idle' && !active) onResult?.(phase);
  }, [phase, active, onResult]);
  const level = status.running ? Math.round(status.mic_level * 100) : result?.level ?? 0;
  const live = phase === 'listening' || phase === 'speaking';
  const guide = !desktop ? '请在 Windows 桌面端进行麦克风自检。'
    : pvp ? '竞技游戏保护中，麦克风自检已暂停。'
    : status.running ? '正在伴随。请说「' + (wake ? wake + '，' : '') + '你听得到我说话吗」，正常会回复「听得到」。停止伴随后可独立自检。'
    : tips[phase];
  return (
    <Card padding={3}>
      <VStack gap={2}>
        <HStack align="center" justify="between" wrap="wrap" gap={2}>
          <Heading level={4}>麦克风自检</Heading>
          {active ? (
            <Button size="sm" variant="ghost" label="取消检测" onClick={() => { finish(true); setPhase('cancelled'); }} />
          ) : status.running ? (
            <Text size="sm" type="supporting">伴随中 · 实时电平</Text>
          ) : (
            <HStack gap={2} wrap="wrap">
              {['missing_model', 'asr_failed'].includes(phase) &&
                <Button size="sm" variant="ghost" label="检查语音设置" onClick={openModels} />}
              <Button size="sm" variant="ghost" label="试听提示音" isDisabled={!desktop || pvp}
                onClick={() => {
                  setSoundHint('没听到短提示音？请检查 Windows 默认输出设备和应用音量。');
                  void dispatchCoreCommand({cmd: 'test_earcon'}).catch(() => setSoundHint('提示音请求失败，请重试。'));
                }} />
              <Button size="sm" variant="primary" label={phase === 'idle' ? '一键试麦' : '重新检测'}
                isDisabled={!desktop || pvp} onClick={() => void start()} />
            </HStack>
          )}
        </HStack>
        <Text size="sm">{guide}</Text>
        {soundHint && !active && !pvp && !status.running &&
          <Text size="sm" type="supporting">{soundHint}</Text>}
        {!pvp && (live || status.running) && <ProgressBar label={status.running ? '麦克风输入' : '输入电平 · 剩余 ' + result?.remaining + ' 秒'}
          value={level} max={100} variant={level >= 5 ? 'success' : 'neutral'} hasValueLabel />}
        {!status.running && !pvp && result?.device && phase !== 'cancelled' &&
          <Text size="sm" type="supporting">{result.device} · 峰值 {result.peak}%</Text>}
        {!pvp && (ptt || wake) && <Text size="sm" type="supporting">
          {protectedChat && wake ? '开黑麦自动保护已触发。' : ''}
          {ptt ? '正式对话时按住 ' + (config.ptt_hotkey || 'F8') + ' 说话，松开发送。' : ''}
          {wake ? '正式对话先喊「' + wake + '」。' : ''}
        </Text>}
      </VStack>
    </Card>
  );
}
