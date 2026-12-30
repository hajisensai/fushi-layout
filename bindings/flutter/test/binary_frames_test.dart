import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:fushi_layout/session.dart';

Future<Uint8List> _png(int height, int color) async {
  final recorder = ui.PictureRecorder();
  ui.Canvas(recorder).drawColor(ui.Color(color), ui.BlendMode.src);
  final picture = recorder.endRecording();
  final image = await picture.toImage(2, height);
  picture.dispose();
  try {
    return (await image.toByteData(format: ui.ImageByteFormat.png))!
        .buffer
        .asUint8List();
  } finally {
    image.dispose();
  }
}

class _Frames implements FlTransport {
  _Frames(this.full, this.strip);
  Object? full;
  final Object strip;

  @override
  Future<Map<String, dynamic>> send(Map<String, dynamic> message) async {
    final request = message['request'] as Map<String, dynamic>;
    final op = request['op'];
    final common = <String, dynamic>{
      'protocol': 1,
      'document': 1,
      'revision': 0,
      'viewport': [2, 2],
      'dpr': 1,
      'semantics': [],
    };
    if (op == 'close') return {...common, 'closed': true};
    if (op == 'native_page') {
      return {
        ...common,
        'chapter': 'c',
        'total': 0,
        'pages': 1,
        'page': 0,
        'count': 0,
        'unplaced': 0,
        'side': 'right',
        'reverse': false,
        'ordered': true,
        'first': null,
        'last': null,
        'selected': null,
        'landing': 'page',
        'area': {'x': 0, 'y': 0, 'width': 2, 'height': 2},
        'png': full,
      };
    }
    final scrolling = op == 'scroll';
    if (scrolling) {
      expect(request['retained']['offsets'], [
        [0, 0]
      ]);
    }
    return {
      ...common,
      'schema': 'fl-display/2',
      'generation': 0,
      'units': 0,
      'scroll': [0, scrolling ? 1 : 0],
      'limits': [
        [0, 0],
        [0, 1]
      ],
      if (scrolling)
        'reuse': {
          'index': 0,
          'delta': [0, -1],
          'strip': [0, 1, 2, 1]
        },
      'png': scrolling ? strip : full,
    };
  }

  @override
  Future<void> close() async {}
}

class _DrainingTransport extends _Frames {
  _DrainingTransport(Object? full) : super(full, Uint8List(0));
  final closing = Completer<void>();
  final released = Completer<void>();
  int calls = 0;

  @override
  Future<void> close() {
    calls++;
    closing.complete();
    return released.future;
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const settings = FlSettings(size: ui.Size(2, 2));
  test('多个关闭请求都等候在途帧和底层资源释放', () async {
    final source = _DrainingTransport(await _png(2, 0xff112233));
    final session = FlSession(source);
    final loading = session.load('<p></p>', settings);
    final first = session.close();
    bool finished = false;
    final second = session.close().then<void>((_) => finished = true);
    (await loading).image.dispose();
    await source.closing.future;
    await expectLater(session.load('<p></p>', settings), throwsStateError);
    try {
      expect(finished, isFalse);
    } finally {
      source.released.complete();
      await Future.wait([first, second]);
    }
    await session.close();
    expect(source.calls, 1);
  });
  test('并发关闭时所有调用方均能观察到同一销毁错误', () async {
    final source = _DrainingTransport(null);
    final session = FlSession(source);
    final failure = StateError('宿主销毁失败');
    final a = expectLater(session.close(), throwsA(same(failure)));
    await source.closing.future;
    final b = expectLater(session.close(), throwsA(same(failure)));
    source.released.completeError(failure);
    await Future.wait([a, b]);
    expect(source.calls, 1);
  });
  for (final binary in [true, false]) {
    test(binary ? '原生字节视图支持首帧、滚动条带和原生页' : '标准流 Base64 和原生字节的输出一致', () async {
      Object encode(Uint8List png) {
        if (!binary) return base64Encode(png);
        final envelope = Uint8List.fromList([7, 8, ...png, 9]);
        return Uint8List.sublistView(envelope, 2, envelope.length - 1)
            .asUnmodifiableView();
      }

      final source = _Frames(
          encode(await _png(2, 0xffff0000)), encode(await _png(1, 0xff0000ff)));
      final session = FlSession(source);
      addTearDown(session.close);
      final first = await session.loadChapter('<div></div>', settings,
          chapter: 'c', units: 0);
      addTearDown(first.image.dispose);
      final next = await session.scrollTo(first.version, const ui.Offset(0, 1));
      addTearDown(next.image.dispose);
      final pixels = (await next.image.toByteData())!.buffer.asUint8List();
      expect(pixels,
          [255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255]);
      final page = await session.pageAt(next.version, 0);
      addTearDown(page.image.dispose);
      expect((await page.image.toByteData())!.buffer.asUint8List(),
          (await first.image.toByteData())!.buffer.asUint8List());
    });
  }
  test('错类型的 PNG 不进入缓存，后续有效帧仍可解码', () async {
    final source = _Frames(<int>[1, 2], Uint8List(0));
    final session = FlSession(source);
    addTearDown(session.close);
    await expectLater(session.load('<p></p>', settings), throwsFormatException);
    source.full = await _png(2, 0xff112233);
    final frame = await session.load('<p></p>', settings);
    frame.image.dispose();
  });
}
