import 'dart:async';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter/widgets.dart';
import 'package:fushi_layout/native_transport.dart';
import 'package:fushi_layout/session.dart';

import 'bridge.dart';
import 'corpus.dart' show Surface;
import 'measurements.dart';
import 'reader.dart' show Book;

/// 不将管线注册到桌面窗口。逻辑约束、物理约束、组件查询和读回倍率使用同一个视口。
final class WindowsHost implements OffscreenHost {
  WindowsHost(this.scenario, this.measurements);

  final Scenario scenario;
  final Measurements measurements;
  final PipelineOwner pipeline = PipelineOwner();
  final BuildOwner owner = BuildOwner(
    focusManager: WidgetsBinding.instance.focusManager,
  );
  late final RenderObjectToWidgetElement<RenderBox> element;
  @override
  final RenderRepaintBoundary boundary = RenderRepaintBoundary();

  @override
  void prepare(FlSettings view) {
    final configuration = ViewConfiguration(
      logicalConstraints: BoxConstraints.tight(view.size),
      physicalConstraints: BoxConstraints.tight(view.size * view.dpr),
      devicePixelRatio: view.dpr,
    );
    final surface = RenderView(
      view: ui.PlatformDispatcher.instance.views.single,
      configuration: configuration,
      child: boundary,
    );
    pipeline.rootNode = surface;
    surface.prepareInitialFrame();
    element = RenderObjectToWidgetAdapter<RenderBox>(
      container: boundary,
      child: MediaQuery(
        data: MediaQueryData(size: view.size, devicePixelRatio: view.dpr),
        child: Directionality(
          textDirection: TextDirection.ltr,
          child: ValueListenableBuilder<Widget>(
            valueListenable: content,
            builder: (context, child, previous) => child,
          ),
        ),
      ),
    ).attachToRenderTree(owner);
    paint();
    if (boundary.size != view.size || surface.size != view.size) {
      throw StateError('离屏视口尺寸不符');
    }
  }

  @override
  void paint() {
    owner.buildScope(element);
    pipeline.flushLayout();
    pipeline.flushCompositingBits();
    pipeline.flushPaint();
    owner.finalizeTree();
  }

  // 首次 send 发生在 cold 计时内，包含 DLL 加载、工作 isolate 启动和授权字体交付。
  late final Future<FlNativeTransport> _connection = FlNativeTransport.start(
    interactive: scenario.item == 'popup' || scenario.item == 'srs',
    assets: [FlNativeAsset(FlAssetKind.font, 'font.ttf', scenario.font)],
  );

  @override
  Future<Map<String, dynamic>> send(Map<String, dynamic> message) async =>
      (await _connection).send(message);

  @override
  Future<void> close() async => (await _connection).close();

  @override
  void accept(
    String stage,
    int index,
    String operation,
    int value,
    Uint8List pixels,
  ) {
    measurements.accept(
      stage,
      index,
      operation,
      value,
      timer.elapsedMicroseconds,
      phases,
      pixels,
    );
  }
}

Never fail(Object error, StackTrace? trace) {
  stderr.writeln('Flutter 离屏采样失败 $error\n$trace');
  exit(2);
}

Future<void> main(List<String> arguments) async {
  try {
    WidgetsFlutterBinding.ensureInitialized();
    FlutterError.onError = (details) => fail(details.exception, details.stack);
    ui.PlatformDispatcher.instance.onError = fail;
    final scenario = Scenario.load(arguments);
    final output = File(arguments.last)..createSync(exclusive: true);
    final stream = output.openSync(mode: FileMode.append);
    try {
      final measurements = Measurements(scenario, stream);
      offscreen = WindowsHost(scenario, measurements);
      final config = scenario.config;
      final DeviceBenchmark benchmark = scenario.item == 'reader'
          ? Book(config)
          : Surface(config);
      await benchmark.run().timeout(const Duration(minutes: 3));
      measurements.finish();
    } finally {
      stream.closeSync();
    }
    exit(0);
  } catch (error, trace) {
    fail(error, trace);
  }
}
