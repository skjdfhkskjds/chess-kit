"""Independent Decimal Newton solver for logistic-penta-v1 reference values."""
from decimal import Decimal as D, getcontext
from pathlib import Path

getcontext().prec = 60

def mean(elo):
    return 1 / (1 + D(10) ** (-D(elo)/400))

def likelihood(counts, p):
    w = [D(n)+D("0.001") for n in counts]
    total = sum(w)
    low, high = -1/(1-p), 1/p
    x = D(0)
    for _ in range(240):
        delta = [D(i)/4-p for i in range(5)]
        f = sum(a*d/(1+x*d) for a,d in zip(w,delta))
        if abs(f) < D("1e-48"):
            break
        derivative = -sum(a*d*d/(1+x*d)**2 for a,d in zip(w,delta))
        if f > 0:
            low = x
        else:
            high = x
        candidate = x - f/derivative
        x = candidate if low < candidate < high else (low+high)/2
    probabilities = [a/total/(1+x*d) for a,d in zip(w,delta)]
    assert abs(sum(probabilities)-1) < D("1e-45")
    assert abs(sum(D(i)/4*a for i,a in enumerate(probabilities))-p) < D("1e-45")
    return sum(a*q.ln() for a,q in zip(w,probabilities))

rows = ["n0,n1,n2,n3,n4,elo0,elo1,llr"]
for c in [[0,0,1,0,0],[1,0,0,0,0],[0,0,0,0,1],[3,9,21,15,5],[100,200,300,200,100],[0,0,10000,0,0]]:
    llr = likelihood(c,mean(10))-likelihood(c,mean(0))
    rows.append(",".join(map(str,c+[0,10]))+","+str(llr))
Path(__file__).with_name("logistic-penta-v1.csv").write_text("\n".join(rows)+"\n")
