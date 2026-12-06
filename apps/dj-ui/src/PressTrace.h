// A press trace on demand: what is under the mouse when a button is pressed (owner's report, 06.12).
//
// The lines go through the shell's own log (the sink given by the caller), because the report is read from the log
// file, not from a terminal. Mouse moves are printed only with HAULER_TRACE_PRESSES=1.
#pragma once

#include <QString>

#include <functional>

class QQuickWindow;

void installPressTrace(QQuickWindow *window, std::function<void(const QString &)> sink);
