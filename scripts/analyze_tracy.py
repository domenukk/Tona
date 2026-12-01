import json


def inspect(path):
    with open(path, "r") as f:
        data = json.load(f)

    print("Root keys:", list(data.keys()))
    if "threads" in data:
        print(f"Threads count: {len(data['threads'])}")
        t = data["threads"][0]
        print("Thread 0 keys:", list(t.keys()))

        if "stringArray" in t:
            sa = t["stringArray"]
            print(f"stringArray type: {type(sa)}")
            if isinstance(sa, list):
                print(f"stringArray len: {len(sa)}")
                if len(sa) > 0:
                    print(f"stringArray[0]: {sa[0]}")
        else:
            print("stringArray NOT found in Thread 0")

        if "stringTable" in t:
            st = t["stringTable"]
            print(f"stringTable type: {type(st)}")
            if isinstance(st, dict):
                print("stringTable keys:", list(st.keys()))
                if "string" in st:
                    print(f"stringTable['string'] len: {len(st['string'])}")
                if "strings" in st:
                    print(f"stringTable['strings'] len: {len(st['strings'])}")
            elif isinstance(st, list):
                print(f"stringTable len: {len(st)}")
        else:
            print("stringTable NOT found in Thread 0")

        if "funcTable" in t:
            ft = t["funcTable"]
            print(f"funcTable type: {type(ft)}")
            if isinstance(ft, dict):
                print("funcTable keys:", list(ft.keys()))
                for k in ft.keys():
                    val = ft[k]
                    if isinstance(val, list):
                        print(f"  funcTable['{k}'] len: {len(val)}")
        else:
            print("funcTable NOT found in Thread 0")


if __name__ == "__main__":
    inspect("profile.json")
