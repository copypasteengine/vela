#!/usr/bin/env python3
"""Summarize actual Vela samples by phase. A duration flag is not a stability verdict."""
import argparse
import json
import math
import statistics
from pathlib import Path


def summarize(directory):
    status = json.loads((directory / 'status.json').read_text(encoding='utf-8'))
    phases = {}
    errors = gaps = samples = 0
    with (directory / 'samples.jsonl').open(encoding='utf-8') as source:
        for line in source:
            sample = json.loads(line)
            samples += 1
            errors += len(sample.get('errors', []))
            gaps += bool(sample.get('gap'))
            phase = phases.setdefault(sample['phase'], dict(samples=0, cpu=[], rss=[], readBytes=0, writtenBytes=0, errors=0, gaps=0, processIds=set()))
            phase['samples'] += 1
            phase['errors'] += len(sample.get('errors', []))
            phase['gaps'] += bool(sample.get('gap'))
            # Do not count sleep gaps or unreadable processes as zero CPU/RSS.
            if not sample.get('gap') and not sample.get('errors'):
                if sample.get('cpuPercent') is not None:
                    phase['cpu'].append(sample['cpuPercent'])
                phase['rss'].append(sample['rssBytes'])
            for process in sample['processes']:
                phase['processIds'].add((process['pid'], process['start']))
                phase['readBytes'] += process.get('readDelta') or 0
                phase['writtenBytes'] += process.get('writeDelta') or 0
    for phase in phases.values():
        cpu, rss = sorted(phase.pop('cpu')), phase.pop('rss')
        phase.update(cpuP50=statistics.median(cpu) if cpu else None,
                     cpuP95=cpu[max(0, math.ceil(len(cpu) * .95) - 1)] if cpu else None,
                     rssFirst=rss[0] if rss else None, rssLast=rss[-1] if rss else None,
                     rssPeak=max(rss) if rss else None, validCpuSamples=len(cpu))
        phase['processIdentities'] = len(phase.pop('processIds'))
    return dict(platform=status.get('platform'), completeDuration=bool(status.get('complete')),
                requestedHours=status.get('requestedHours'), elapsedSeconds=status.get('elapsedSeconds'),
                reason=status.get('reason'), samples=samples, readErrors=errors, gaps=gaps, phases=phases,
                verdict='Needs review of scenario coverage, process coverage and application behavior; duration completion alone is not PASS.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--out', type=Path, help='Write UTF-8 JSON directly instead of relying on shell redirection')
    args = parser.parse_args()
    text = json.dumps(summarize(args.directory), ensure_ascii=False, indent=2)
    if args.out:
        args.out.write_text(text + '\n', encoding='utf-8')
    else:
        print(text)


if __name__ == '__main__':
    main()
