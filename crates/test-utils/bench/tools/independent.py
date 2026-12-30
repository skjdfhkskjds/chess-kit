#!/usr/bin/env python3

import hashlib
import json
import sys
from pathlib import Path


import chess
import chess.engine


def reached_result(board):
    # Arena claims draws at the reached position, without prospective claims.
    if board.is_checkmate():
        return ("checkmate", not board.turn)
    if board.is_stalemate():
        return ("stalemate", None)
    if board.is_repetition(3):
        return ("repetition", None)
    if board.halfmove_clock >= 100:
        return ("fifty_move_rule", None)
    if board.is_insufficient_material():
        return ("dead_material", None)
    return None


def main(binary, directory):
    root = Path(directory)
    manifest = json.loads((root / "manifest.json").read_text())
    profile = manifest["profile"]
    totals = {"wins": 0, "draws": 0, "losses": 0}
    digest = hashlib.sha256(Path(binary).read_bytes()).hexdigest()
    for key in ("baseline", "candidate"):
        if profile[key]["process"]["sha256"] != digest:
            raise ValueError("both seats must use the supplied binary")
    if profile["hash_mb"] != 1 or profile["depth"] != 2 or profile.get("clock_ms") or profile.get("sprt"):
        raise ValueError("requires the paired depth-two example")
    mismatch = False
    schedule = [
        line.split("\t") for line in (root / "schedule.tsv").read_text().splitlines()
        if line and not line.startswith("#")
    ]
    for index, row in enumerate(schedule):
        pair, opening_index, candidate_white, depth, opening_id, fen, prefix = row
        recorded = json.loads((root / f"game-{index}.json").read_text())
        board = chess.Board(fen)
        for text in prefix.split():
            board.push_uci(text)
        start_board = board.copy(stack=True)
        independent_moves = []
        divergence = None
        engines = []
        try:
            for _ in range(2):
                engine = chess.engine.SimpleEngine.popen_uci(str(Path(binary).resolve()), timeout=10)
                engine.configure({"Hash": 1})
                engines.append(engine)
            token = object()
            while reached_result(board) is None:
                if len(independent_moves) >= profile["maximum_plies"]:
                    raise RuntimeError("independent game exceeded ply cap")
                reply = engines[0 if board.turn else 1].play(
                    board, chess.engine.Limit(depth=2), game=token
                ).move
                if reply is None or reply not in board.legal_moves:
                    raise RuntimeError("engine returned missing or illegal move")
                text = reply.uci()
                offset = len(independent_moves)
                expected = recorded["moves"][offset] if offset < len(recorded["moves"]) else None
                if divergence is None and text != expected:
                    divergence = {"ply": offset, "recorded": expected, "independent": text}
                independent_moves.append(text)
                board.push(reply)
        finally:
            for engine in engines:
                try:
                    engine.quit()
                except (chess.engine.EngineError, TimeoutError):
                    engine.close()
        result, winner = reached_result(board)
        candidate = candidate_white == "true"
        totals["draws" if winner is None else "wins" if winner == candidate else "losses"] += 1
        recorded_board = start_board
        for text in recorded["moves"]:
            if reached_result(recorded_board):
                raise RuntimeError(f"recorded game {index} continues after termination")
            recorded_board.push_uci(text)
        recorded_result = reached_result(recorded_board)
        if divergence is None and len(independent_moves) != len(recorded["moves"]):
            divergence = {"ply": len(independent_moves), "recorded": "extra moves", "independent": None}
        report = {
            "game": index, "pair_id": int(pair), "opening": opening_id,
            "first_divergence": divergence, "termination": result,
            "winner": None if winner is None else "white" if winner else "black",
            "plies": len(independent_moves), "recorded_rules_result": recorded_result,
        }
        mismatch |= (
            divergence is not None
            or recorded_result != (result, winner)
            or recorded["termination"] != result
            or recorded["winner"] != report["winner"]
        )
        print(json.dumps(report), flush=True)
    print(json.dumps({
        "summary": totals, "python_chess": chess.__version__,
        "hash_mb": 1, "depth": 2,
        "binary_sha256": digest,
        "note": "Independent play uses the supplied binary for both colors.",
    }), flush=True)
    if mismatch:
        raise SystemExit("independent replay disagrees")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: independent.py BINARY RUN_DIR")
    main(*sys.argv[1:])
