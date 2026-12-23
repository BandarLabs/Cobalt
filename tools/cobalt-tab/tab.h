#pragma once
#include <QPushButton>

namespace cobalt {
bool matches(const QByteArray &version, int qt);
QPushButton *attach(QWidget *navigation, bool alongside);
}
