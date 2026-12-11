import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';

void main() {
  final String? manifestPath = Platform.environment['FL_RENDER_MANIFEST'];
  test('绘制 Rust 布局场景', skip: manifestPath == null, () async {
    final List<dynamic> jobs =
        jsonDecode(await File(manifestPath!).readAsString()) as List<dynamic>;
    for (final Map<String, dynamic> job in jobs.cast<Map<String, dynamic>>()) {
      final File input = File(job['input'] as String);
      final File output = File(job['output'] as String);
      await _render(input, output);
    }
  }, timeout: const Timeout(Duration(minutes: 8)));
}

Future<void> _render(File input, File output) async {
  final Map<String, dynamic> scene =
      jsonDecode(await input.readAsString()) as Map<String, dynamic>;
  final Map<String, dynamic> viewport =
      scene['viewport'] as Map<String, dynamic>;
  final double dpr = (scene['device_pixel_ratio'] as num).toDouble();
  final double scale = (scene['font_scale'] as num).toDouble();
  final int width = ((viewport['width'] as num) * dpr).round();
  final int height = ((viewport['height'] as num) * dpr).round();
  final Map<String, dynamic> palette = scene['palette'] as Map<String, dynamic>;
  final Map<String, ui.Path> outlines =
      (scene['outlines'] as Map<String, dynamic>).map(
        (String id, dynamic path) =>
            MapEntry<String, ui.Path>(id, _decodePath(path as List<dynamic>)),
      );
  final ui.PictureRecorder recorder = ui.PictureRecorder();
  final ui.Canvas canvas = ui.Canvas(recorder)
    ..drawColor(
      _decodeColor(palette['paper'] as List<dynamic>),
      ui.BlendMode.src,
    );
  final ui.Paint paint = ui.Paint()
    ..color = _decodeColor(palette['ink'] as List<dynamic>);
  canvas.scale(dpr);
  for (final Map<String, dynamic> glyph
      in (scene['glyphs'] as List<dynamic>).cast<Map<String, dynamic>>()) {
    final ui.Path path = outlines[(glyph['id'] as int).toString()]!;
    canvas.save();
    canvas.translate(
      (glyph['x'] as num).toDouble(),
      (glyph['y'] as num).toDouble(),
    );
    canvas.scale(scale, -scale);
    canvas.drawPath(path, paint);
    canvas.restore();
  }

  final ui.Picture picture = recorder.endRecording();
  try {
    final ui.Image image = await picture.toImage(width, height);
    try {
      final data = await image.toByteData(format: ui.ImageByteFormat.png);
      if (data == null) throw StateError('Flutter 无法编码截图 ${output.path}');
      await output.parent.create(recursive: true);
      await output.writeAsBytes(
        data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes),
      );
    } finally {
      image.dispose();
    }
  } finally {
    picture.dispose();
  }
}

ui.Color _decodeColor(List<dynamic> value) {
  final List<int> rgba = value.cast<int>();
  return ui.Color.fromARGB(rgba[3], rgba[0], rgba[1], rgba[2]);
}

ui.Path _decodePath(List<dynamic> commands) {
  final ui.Path path = ui.Path();
  for (final Map<String, dynamic> segment
      in commands.cast<Map<String, dynamic>>()) {
    final String command = segment['command'] as String;
    if (command == 'close') {
      path.close();
      continue;
    }
    final List<double> p = (segment['points'] as List<dynamic>)
        .cast<num>()
        .map((num value) => value.toDouble())
        .toList();
    switch (command) {
      case 'move':
        path.moveTo(p[0], p[1]);
      case 'line':
        path.lineTo(p[0], p[1]);
      case 'quad':
        path.quadraticBezierTo(p[0], p[1], p[2], p[3]);
      case 'cubic':
        path.cubicTo(p[0], p[1], p[2], p[3], p[4], p[5]);
      default:
        throw FormatException('不支持的绘制指令 $command');
    }
  }
  return path;
}
