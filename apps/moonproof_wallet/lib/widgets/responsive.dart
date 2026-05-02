import 'package:flutter/material.dart';

/// Width breakpoints. Match Material 3's compact / medium / expanded
/// classes — under 600 = phone, 600–840 = tablet portrait /
/// foldables, 840+ = desktop / tablet landscape.
class Breakpoints {
  static const double compactMax = 600;
  static const double mediumMax = 840;
}

/// `true` when the running window is narrower than the compact
/// breakpoint. Use to switch between phone-style stacked layouts
/// and desktop-style side-by-side ones.
bool isCompact(BuildContext context) =>
    MediaQuery.sizeOf(context).width < Breakpoints.compactMax;

/// `true` when the running window is at least the medium breakpoint
/// — useful for "show details panel" / "two-column form" decisions.
bool isMedium(BuildContext context) =>
    MediaQuery.sizeOf(context).width >= Breakpoints.compactMax;

/// Wrap a body widget so it stretches edge-to-edge on phones and
/// stays centered with a sensible reading width on desktop.
///
/// `maxWidth` defaults to 720 (tight forms / list views) — pass 960
/// for content that benefits from the extra width (Home with the
/// balance card + activity preview).
class ResponsiveBody extends StatelessWidget {
  const ResponsiveBody({
    super.key,
    required this.child,
    this.maxWidth = 720,
    this.padding = const EdgeInsets.symmetric(horizontal: 16),
  });

  final Widget child;
  final double maxWidth;
  final EdgeInsetsGeometry padding;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: ConstrainedBox(
        constraints: BoxConstraints(maxWidth: maxWidth),
        child: Padding(
          padding: padding,
          child: child,
        ),
      ),
    );
  }
}
