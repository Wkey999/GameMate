# 影之刃零只读适配的参考与许可

GameMate 通过已有 UE4SS 在游戏线程读取属性。仅在收到桌面端前台心跳时采样。新字段均为可选值，旧版桌面端和脚本仍可使用基础实况。

- [PhantomGladiator](https://github.com/LingYi-Liang/PhantomGladiator) 的 hun_weapons.lua、hun_shachi.lua、hun_weapon_catalog.lua、hun_shachi_data.lua 和 tools/build_teleport_places.py 提供了槽位接口、资源名、地图标识参考。仅保留能唯一对应中文名的资源标识，不含装备写入、角色替换或传送功能。
- [pbz-tension-hud](https://github.com/Way2top/pbz-tension-hud/blob/main/src/main.lua) 提供了首领血条名称控件的读取参考。
- [UE4SS](https://docs.ue4ss.com/v4.0.0/lua-api/global-functions/executeingamethread.html) 用于调度。没有新增帧回调、扫描或外部依赖。

## LingYi-Liang/PhantomGladiator

MIT License

Copyright (c) 2026 LingYi-Liang

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Way2top/pbz-tension-hud

MIT License

Copyright (c) 2026 pbz-tension-hud contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

GameMate 未使用该项目的字体或 UI 资源。
