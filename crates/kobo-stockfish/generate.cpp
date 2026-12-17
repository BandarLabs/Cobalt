#define COBALT_32BIT_TABLES
// SPDX-License-Identifier: GPL-3.0-or-later
// Use the upstream algorithms at build time. No downloaded weights or tables.
#include <fstream>
#include "../../third_party/stockfish/src/bitboard.cpp"
#include "../../third_party/stockfish/src/bitbase.cpp"

int main() {
    Bitboards::init();
    Bitbases::init();
    std::ofstream data("tables.inc");
    data << "static const uint32_t KPKBitbase[] = {\n";
    for (auto word : KPKBitbase)
        data << word << "U,\n";
    data << "};\n";
    for (auto magics : {RookMagics, BishopMagics}) {
        data << "static const Bitboard " << (magics == RookMagics ? "Rooks" : "Bishops") << "[] = {\n";
        for (int i = 0; i < SQUARE_NB; ++i)
            data << magics[i].magic << "ULL,\n";
        data << "};\n";
    }
    data.close();
    return data.fail();
}
