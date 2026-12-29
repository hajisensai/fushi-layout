import 'dart:io';

import 'package:fl_view_example/native.dart' show readerAssets;
import 'package:fushi_layout/native_transport.dart';
import 'package:fushi_layout/preview_transport.dart';
import 'package:fushi_layout/session.dart';

// 独立阅读器工程使用随包 DLL 和 Flutter 资源清单，普通示例沿用桌面预览进程。
// 提供原生库后任何加载错误都直接失败，不回退到进程。
Future<FlTransport> connectReader() async {
  final library = Platform.environment['FL_TEST_READER_LIBRARY'];
  if (library != null) {
    return FlNativeTransport.start(
        libraryPath: library, assets: await readerAssets());
  }
  final root = Directory.current.parent.parent.parent.path;
  return PreviewTransport.start(
      executable: Platform.environment['FL_TEST_EXE'] ??
          '$root/target/release/examples/fl_view_host${Platform.isWindows ? ".exe" : ""}',
      resourceRoot:
          Platform.environment['FL_TEST_FONTS'] ?? '$root/conformance/fonts');
}
