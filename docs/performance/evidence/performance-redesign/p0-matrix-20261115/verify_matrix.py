from pathlib import Path
from collections import defaultdict,Counter
import json,statistics,gzip,hashlib,shutil
import sys
root=Path(sys.argv[1]).resolve() if len(sys.argv)>1 else Path(__file__).resolve().parent
rows=[json.loads(line) for line in (root/'matrix.ndjson').read_text().splitlines()]
assert len(rows)==36, len(rows)
expected={(case,ticks,rep,profile) for rep in range(3) for ticks in (1,3,12) for case,profile in [('wet9',True),('wet9',False),('dry9',True),('vertical1',True)]}
assert {(r['case'],r['ticks'],r['repetition'],r['profile']) for r in rows}==expected
oracles={};groups=defaultdict(list);source_hashes=set();source_shas=set();total_tick_oracles=0
for row in rows:
 assert row['label']==f"{row['case']}-t{row['ticks']}-r{row['repetition']}-"+('profile' if row['profile'] else 'control')
 directory=root/row['label']
 metadata=json.loads((directory/'metadata.json').read_text());source_shas.add(metadata['source_sha'])
 assert metadata['status']=='', metadata['status']
 source_hashes.add((directory/'source-blake3.txt').read_text().strip())
 status=json.loads((directory/'status-0.json').read_text())
 report=(directory/'sample-0.ndjson').read_bytes()
 records=[];partial_line=False
 for line in report.splitlines():
  try:records.append(json.loads(line))
  except json.JSONDecodeError:partial_line=True
 assert not partial_line or row['sample_status']=='timeout'
 stages=[r for r in records if r['event']=='stage']
 ticks=[r for r in records if r['event']=='tick_oracle']
 assert [r['tick'] for r in ticks]==list(range(1,len(ticks)+1))
 for tick in ticks:
  assert tick['residual']==0
  assert tick['hydrology_cells']==(1024 if row['case']=='vertical1' else 9216)
  key=(row['case'],tick['tick'])
  if key in oracles:assert oracles[key]==tick, key
  else:oracles[key]=tick
  if row['case']=='dry9':assert all(value==0 for chunk in tick['water_cells'] for cell in chunk['storage'] for value in cell)
 total_tick_oracles+=len(ticks)
 for stage in stages:
  assert stage['status']=='success', (row['label'],stage['error'])
  assert stage['process_cpu_ticks'] is not None
  assert stage['process_peak_heap_bytes']>=stage['live_heap_bytes']
  if stage['stage']=='tick' and row['profile']:
   costs=stage['costs']['timings'];root_ns=costs['runtime.tick']['inclusive_ns']
   assert sum(t['exclusive_ns'] for t in costs.values())==root_ns
   assert root_ns<=stage['elapsed_ns']
 if row['sample_status']=='success':
  assert row['exit_code']==0 and not partial_line
  assert len(ticks)==row['ticks']
  complete=[r for r in records if r['event']=='complete'];assert len(complete)==1
  assert complete[0]['save_reopen_snapshot_equal'] and complete[0]['replayed_ticks']==0
 else:
  assert row['sample_status']=='timeout' and row['exit_code']!=0
 row['tick_oracles']=len(ticks)
 row['last_stage']=next((r['stage'] for r in reversed(records) if r['event']=='stage_start'),None)
 row['stage_seconds']={name:sum(s['elapsed_ns'] for s in stages if s['stage']==name)/1e9 for name in ('bootstrap','tick','save','open')}
 groups[(row['case'],row['ticks'],row['profile'])].append(row)
assert len(source_hashes)==1 and len(source_shas)==1
summary={'samples':len(rows),'statuses':dict(Counter(r['sample_status'] for r in rows)), 'tick_oracles_checked':total_tick_oracles,'distinct_case_tick_oracles':len(oracles),'source_sha':next(iter(source_shas)),'source_blake3':next(iter(source_hashes)),'groups':[], 'timeouts':[]}
for key, group in sorted(groups.items()):
 good=[r for r in group if r['sample_status']=='success']
 record={'case':key[0],'ticks':key[1],'profile':key[2],'successes':len(good),'timeouts':sum(r['sample_status']=='timeout' for r in group)}
 if good:
  record['median_stage_seconds']={stage:statistics.median(r['stage_seconds'][stage] for r in good) for stage in ('bootstrap','tick','save','open')}
  record['process_elapsed_seconds']=[r['elapsed_seconds'] for r in good]
 summary['groups'].append(record)
for row in rows:
 if row['sample_status']=='timeout':summary['timeouts'].append({key:row[key] for key in ('label','tick_oracles','last_stage','elapsed_seconds')})
(root/'summary.json').write_text(json.dumps(summary,indent=2)+'\n')
print(json.dumps(summary,indent=2))
