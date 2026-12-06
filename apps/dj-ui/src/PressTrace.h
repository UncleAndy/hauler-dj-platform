// A press trace on demand: what is under the mouse when a button is pressed (owner's report, 06.12).
//
// Switched on with HAULER_TRACE_PRESSES=1; silent otherwise.
#pragma once

class QQuickWindow;

void installPressTrace(QQuickWindow *window);
