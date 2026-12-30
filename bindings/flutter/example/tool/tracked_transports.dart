import 'package:flutter_test/flutter_test.dart';
import 'package:fushi_layout/session.dart';

final class TrackedTransports {
  final _opened = <_Tracked>[];
  int _starting = 0;

  Future<FlTransport> watch(Future<FlTransport> process) async {
    _starting++;
    try {
      final tracked = _Tracked(await process);
      _opened.add(tracked);
      return tracked;
    } finally {
      _starting--;
    }
  }

  bool get done => _starting == 0 && _opened.every((p) => p.done);

  void verify({int? count}) {
    expect(_starting, 0);
    expect(_opened, isNotEmpty);
    if (count != null) expect(_opened, hasLength(count));
    for (final p in _opened) {
      expect(p.done, isTrue);
      expect(p.closes, 1);
      expect(p.failure, isNull);
    }
  }
}

// 控件销毁只能发起异步关闭。记录实际桥接层的退出，不能按固定延时推测进程已经结束。
final class _Tracked implements FlTransport {
  _Tracked(this.transport);
  final FlTransport transport;
  int closes = 0;
  bool done = false;
  Object? failure;
  @override
  Future<Map<String, dynamic>> send(Map<String, dynamic> request) =>
      transport.send(request);

  @override
  Future<void> close() async {
    closes++;
    try {
      await transport.close();
    } catch (e) {
      failure = e;
      rethrow;
    } finally {
      done = true;
    }
  }
}
