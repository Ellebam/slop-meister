import json

plan = json.load(open("plan.json"))
print("watering from", plan["start"], "to", plan["end"])
