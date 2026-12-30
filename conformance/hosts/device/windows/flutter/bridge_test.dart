import 'dart:convert';
import 'dart:typed_data';

import 'package:fl_bench/bridge.dart' as bridge;
import 'package:flutter_test/flutter_test.dart';

/// 使用真实采样桥，只替换线程回复，无需创建视图或原生会话。
final class ReuseHost extends Fake implements bridge.OffscreenHost {
  @override
  Future<Map<String, dynamic>> send(Map<String, dynamic> message) async => {
    'protocol': 1,
    'reuse_view': 4,
  };
}

Future<void> observe(Map<String, Object> held) async {
  bridge.phases.clear();
  bridge.requests = 0;
  await bridge.NativeSession(false).send({
    'protocol': 1,
    'request': {'op': 'reflow', 'retained_views': held},
  });
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUp(() => bridge.offscreen = ReuseHost());
  tearDown(() => bridge.offscreen = null);

  const ids = {'document': 3, 'latest': 5, 'earlier': 4};
  test('保留整图及朗读节点时和旧纯整数协商表记录相同复用来源', () async {
    for (final held in [
      ids,
      Map<String, Object>.unmodifiable({...ids, 'reading': true}),
    ]) {
      await observe(held);
      expect(bridge.phases['sourceView'], 4);
      expect(bridge.phases['offeredDocument'], 3);
      expect(bridge.phases['offeredLatest'], 5);
      expect(bridge.phases['offeredEarlier'], 4);
      expect(bridge.phases['bytes'], 0);
    }
  });

  test('混合类型表中的损坏字段不能作为复用凭据', () async {
    for (final key in ids.keys) {
      await expectLater(observe({...ids, key: '4'}), throwsA(isA<TypeError>()));
    }
    await expectLater(observe({...ids, 'reading': 1}), throwsFormatException);
  });

  test('未注入离屏宿主时继续使用原窗口通道及其字节协议', () async {
    bridge.offscreen = null;
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    final calls = <String>[];
    final held = {...ids, 'reading': true};
    messenger.setMockMethodCallHandler(bridge.channel, (call) async {
      calls.add(call.method);
      if (call.method == 'close') return null;
      expect(jsonDecode(utf8.decode(call.arguments as Uint8List)), {
        'op': 'reflow',
        'retained_views': held,
      });
      return [utf8.encode('{"reuse_view":4}'), Uint8List(0)];
    });
    addTearDown(() => messenger.setMockMethodCallHandler(bridge.channel, null));
    await observe(held);
    await bridge.NativeSession(false).close();
    expect(calls, ['send', 'close']);
    expect(bridge.phases['sourceView'], 4);
    expect(bridge.phases['offeredEarlier'], 4);
    expect(bridge.phases['bytes'], 0);
  });
}
