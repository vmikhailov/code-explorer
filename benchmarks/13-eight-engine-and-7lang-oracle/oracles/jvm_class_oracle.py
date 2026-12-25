"""
Pure-Python JVM .class bytecode call-graph oracle for BOTH Java (javac) and Kotlin (kotlinc/Gradle).
Parses JVM classfile ConstantPool, interfaces/superclass, SourceFile attribute, and Code bytecode
instructions (invokevirtual, invokespecial, invokestatic, invokeinterface) directly from compiled
.class files — 100% compiler-verified with zero external dependencies!
"""
import json
import re
import struct
import sys
from collections import defaultdict
from pathlib import Path

# Bytecode instruction operand sizes (excluding 1-byte opcode); special variable-length ops handled explicitly
OPCODE_OPERAND_LEN = {
    0x10: 1, 0x11: 2, 0x12: 1, 0x13: 2, 0x14: 2,
    0x15: 1, 0x16: 1, 0x17: 1, 0x18: 1, 0x19: 1,
    0x36: 1, 0x37: 1, 0x38: 1, 0x39: 1, 0x3a: 1,
    0x84: 2,
    0x99: 2, 0x9a: 2, 0x9b: 2, 0x9c: 2, 0x9d: 2, 0x9e: 2,
    0x9f: 2, 0xa0: 2, 0xa1: 2, 0xa2: 2, 0xa3: 2, 0xa4: 2,
    0xa5: 2, 0xa6: 2, 0xa7: 2, 0xa8: 2, 0xa9: 1,
    0xb2: 2, 0xb3: 2, 0xb4: 2, 0xb5: 2,
    0xb6: 2, 0xb7: 2, 0xb8: 2, 0xb9: 4, 0xba: 4,
    0xbb: 2, 0xbc: 1, 0xbd: 2, 0xc0: 2, 0xc1: 2,
    0xc5: 3, 0xc6: 2, 0xc7: 2, 0xc8: 4, 0xc9: 4,
}


def parse_classfile(data: bytes):
    pos = 0
    magic, minor, major = struct.unpack_from(">IHH", data, pos)
    pos += 8
    assert magic == 0xCAFEBABE, "Invalid classfile magic"
    cp_count = struct.unpack_from(">H", data, pos)[0]
    pos += 2
    cp = [None] * cp_count
    i = 1
    while i < cp_count:
        tag = data[pos]
        pos += 1
        if tag == 1:  # Utf8
            ln = struct.unpack_from(">H", data, pos)[0]
            pos += 2
            cp[i] = ("utf8", data[pos:pos + ln].decode("utf-8", errors="replace"))
            pos += ln
        elif tag in (3, 4):  # Int, Float
            pos += 4
            cp[i] = ("num", None)
        elif tag in (5, 6):  # Long, Double (takes 2 slots)
            pos += 8
            cp[i] = ("num2", None)
            i += 1
        elif tag in (7, 8, 16, 19, 20):  # Class, String, MethodType, Module, Package
            idx = struct.unpack_from(">H", data, pos)[0]
            pos += 2
            cp[i] = (tag, idx)
        elif tag in (9, 10, 11, 12, 17, 18):  # Fieldref, Methodref, InterfaceMethodref, NameAndType, Dynamic, InvokeDynamic
            a, b = struct.unpack_from(">HH", data, pos)
            pos += 4
            cp[i] = (tag, a, b)
        elif tag == 15:  # MethodHandle
            kind, idx = struct.unpack_from(">BH", data, pos)
            pos += 3
            cp[i] = (15, kind, idx)
        else:
            raise ValueError(f"Unknown CP tag {tag} at {pos-1}")
        i += 1

    def utf8(idx):
        return cp[idx][1] if idx and cp[idx] and cp[idx][0] == "utf8" else ""

    def class_name(idx):
        if idx and cp[idx] and cp[idx][0] == 7:
            return utf8(cp[idx][1])
        return ""

    def nat(idx):
        if idx and cp[idx] and cp[idx][0] == 12:
            return utf8(cp[idx][1]), utf8(cp[idx][2])
        return "", ""

    access_flags, this_cls_idx, super_cls_idx = struct.unpack_from(">HHH", data, pos)
    pos += 6
    this_cls = class_name(this_cls_idx)
    super_cls = class_name(super_cls_idx)
    is_interface = bool(access_flags & 0x0200)

    iface_count = struct.unpack_from(">H", data, pos)[0]
    pos += 2
    interfaces = []
    for _ in range(iface_count):
        interfaces.append(class_name(struct.unpack_from(">H", data, pos)[0]))
        pos += 2

    # Skip fields
    fields_count = struct.unpack_from(">H", data, pos)[0]
    pos += 2
    for _ in range(fields_count):
        pos += 6
        ac = struct.unpack_from(">H", data, pos)[0]
        pos += 2
        for _ in range(ac):
            pos += 2
            al = struct.unpack_from(">I", data, pos)[0]
            pos += 4 + al

    # Parse methods
    methods = []
    methods_count = struct.unpack_from(">H", data, pos)[0]
    pos += 2
    for _ in range(methods_count):
        m_flags, m_name_idx, m_desc_idx, m_attr_count = struct.unpack_from(">HHHH", data, pos)
        pos += 8
        m_name = utf8(m_name_idx)
        m_desc = utf8(m_desc_idx)
        is_synthetic = bool(m_flags & 0x1000) or bool(m_flags & 0x0040)
        calls = []
        first_line = 0
        for _ in range(m_attr_count):
            a_name_idx, a_len = struct.unpack_from(">HI", data, pos)
            pos += 6
            a_name = utf8(a_name_idx)
            a_end = pos + a_len
            if a_name == "Code":
                code_len = struct.unpack_from(">I", data, pos + 4)[0]
                code_start = pos + 8
                code_bytes = data[code_start:code_start + code_len]
                # Parse bytecode instructions
                pc = 0
                n = len(code_bytes)
                while pc < n:
                    op = code_bytes[pc]
                    if op in (0xb6, 0xb7, 0xb8, 0xb9):  # invokevirtual, invokespecial, invokestatic, invokeinterface
                        ref_idx = struct.unpack_from(">H", code_bytes, pc + 1)[0]
                        entry = cp[ref_idx] if ref_idx < len(cp) else None
                        if entry and entry[0] in (10, 11):
                            t_cls = class_name(entry[1])
                            t_name, t_desc = nat(entry[2])
                            calls.append((op, t_cls, t_name, t_desc))
                        pc += 1 + OPCODE_OPERAND_LEN[op]
                    elif op == 0xaa:  # tableswitch
                        pad = (4 - ((pc + 1) % 4)) % 4
                        base = pc + 1 + pad
                        _, low, high = struct.unpack_from(">iii", code_bytes, base)
                        pc = base + 12 + (high - low + 1) * 4
                    elif op == 0xab:  # lookupswitch
                        pad = (4 - ((pc + 1) % 4)) % 4
                        base = pc + 1 + pad
                        _, npairs = struct.unpack_from(">ii", code_bytes, base)
                        pc = base + 8 + npairs * 8
                    elif op == 0xc4:  # wide
                        wop = code_bytes[pc + 1]
                        pc += 6 if wop == 0x84 else 4
                    else:
                        pc += 1 + OPCODE_OPERAND_LEN.get(op, 0)
                # Read LineNumberTable sub-attribute for first_line
                exc_len = struct.unpack_from(">H", data, code_start + code_len)[0]
                sub_pos = code_start + code_len + 2 + exc_len * 8
                sub_count = struct.unpack_from(">H", data, sub_pos)[0]
                sub_pos += 2
                for _ in range(sub_count):
                    sa_name_idx, sa_len = struct.unpack_from(">HI", data, sub_pos)
                    sub_pos += 6
                    if utf8(sa_name_idx) == "LineNumberTable" and sa_len >= 6:
                        lnt_len = struct.unpack_from(">H", data, sub_pos)[0]
                        if lnt_len > 0:
                            _, ln = struct.unpack_from(">HH", data, sub_pos + 2)
                            first_line = ln
                    sub_pos += sa_len
            pos = a_end
        methods.append({
            "name": m_name,
            "desc": m_desc,
            "synthetic": is_synthetic,
            "line": first_line,
            "calls": calls,
        })

    # Class attributes: SourceFile + EnclosingMethod
    source_file = None
    enclosing_method = None
    cls_attr_count = struct.unpack_from(">H", data, pos)[0]
    pos += 2
    for _ in range(cls_attr_count):
        a_name_idx, a_len = struct.unpack_from(">HI", data, pos)
        pos += 6
        a_name = utf8(a_name_idx)
        if a_name == "SourceFile":
            source_file = utf8(struct.unpack_from(">H", data, pos)[0])
        elif a_name == "EnclosingMethod":
            ec_idx, em_idx = struct.unpack_from(">HH", data, pos)
            ec = class_name(ec_idx)
            em_name, _ = nat(em_idx) if em_idx else ("", "")
            enclosing_method = (ec, em_name)
        pos += a_len

    return {
        "name": this_cls,
        "super": super_cls,
        "interfaces": interfaces,
        "is_interface": is_interface,
        "source_file": source_file,
        "enclosing_method": enclosing_method,
        "methods": methods,
    }


def main():
    if len(sys.argv) < 6:
        print("usage: jvm_class_oracle.py <repo_dir> <src_root_rel> <classes_dir> <language> <out_json>")
        sys.exit(2)
    repo_dir = Path(sys.argv[1]).resolve()
    src_roots = [s.strip() for s in sys.argv[2].split(",") if s.strip()]
    classes_dir = Path(sys.argv[3]).resolve()
    language = sys.argv[4]
    out_json = Path(sys.argv[5]).resolve()

    ext = ".kt" if language == "kotlin" else ".java"
    # Map (package_slash, SourceFile) -> repo-relative source file path
    src_map = {}
    src_by_basename = defaultdict(list)
    prod_files = []
    for sr in src_roots:
        root = repo_dir / sr
        if not root.exists():
            continue
        for f in sorted(root.rglob(f"*{ext}")):
            rel = f.relative_to(repo_dir).as_posix()
            prod_files.append(rel)
            pkg_rel = f.parent.relative_to(root).as_posix()
            if pkg_rel == ".":
                pkg_rel = ""
            src_map[(pkg_rel, f.name)] = rel
            src_by_basename[f.name].append(rel)

    prod_files = sorted(set(prod_files))
    # For Kotlin, collect actual source-declared `fun <name>` per file so JVM-synthesized
    # property getters/setters (`getName`, `isNullable`, `setKdoc`) and `@JvmInline` `*-impl`
    # bridge methods are excluded from the source-level call-graph Recall denominator.
    kt_declared_funs = defaultdict(set)
    if language == "kotlin":
        kt_fun_re = re.compile(
            r"\bfun\s+(?:<[^>{}()]+>\s+)?(?:[A-Za-z0-9_?.<>,*\s]+\.)?([A-Za-z_][A-Za-z0-9_]*)\s*\("
        )
        for rel in prod_files:
            txt = (repo_dir / rel).read_text(encoding="utf-8", errors="replace")
            for m in kt_fun_re.finditer(txt):
                kt_declared_funs[rel].add(m.group(1))

    classes = {}
    for cf in sorted(classes_dir.rglob("*.class")):
        info = parse_classfile(cf.read_bytes())
        classes[info["name"]] = info

    def resolve_class_file(cls_internal: str):
        info = classes.get(cls_internal)
        if not info or not info["source_file"]:
            return None
        pkg = cls_internal.rsplit("/", 1)[0] if "/" in cls_internal else ""
        if (pkg, info["source_file"]) in src_map:
            return src_map[(pkg, info["source_file"])]
        cands = src_by_basename.get(info["source_file"], [])
        if len(cands) == 1:
            return cands[0]
        return None

    # Build inheritance hierarchy for virtual/interface dispatch + method lookup
    cls_methods = {}
    children_map = defaultdict(set)
    for cname, info in classes.items():
        cls_methods[cname] = {m["name"] for m in info["methods"]}
        if info["super"] in classes:
            children_map[info["super"]].add(cname)
        for iface in info["interfaces"]:
            if iface in classes:
                children_map[iface].add(cname)

    def resolve_declaring_class(start_cls: str, mname: str):
        cur = start_cls
        visited = set()
        while cur and cur in classes and cur not in visited:
            visited.add(cur)
            if mname in cls_methods.get(cur, set()):
                return cur
            cur = classes[cur]["super"]
        # Check interfaces
        stack = list(classes.get(start_cls, {}).get("interfaces", []))
        while stack:
            ic = stack.pop()
            if ic in visited or ic not in classes:
                continue
            visited.add(ic)
            if mname in cls_methods.get(ic, set()):
                return ic
            stack.extend(classes[ic]["interfaces"])
        return None

    def clean_method_name(raw_name: str, cls_internal: str):
        if raw_name in ("<init>", "<clinit>"):
            return None
        name = raw_name
        if language == "kotlin":
            if "-impl" in name:
                return None
            if name.endswith("$default"):
                name = name[:-8]
            if "$" in name:
                head = name.split("$", 1)[0]
                if not head or head in ("access", "invoke", "lambda"):
                    return None
                name = head
            if name.startswith("component") and name[9:].isdigit():
                return None
        else:
            if name.startswith("lambda$") or name.startswith("access$"):
                return None
        return name

    # Collect prod funcs
    prod_funcs = []
    seen_funcs = set()
    for cname, info in classes.items():
        cfile = resolve_class_file(cname)
        if not cfile:
            continue
        for m in info["methods"]:
            if m["synthetic"]:
                continue
            mname = clean_method_name(m["name"], cname)
            if not mname:
                continue
            k = (cfile, mname)
            if k not in seen_funcs:
                seen_funcs.add(k)
                prod_funcs.append({"file": cfile, "name": mname, "class": cname, "line": m["line"]})

    # Collect call edges
    direct_calls = {}
    iface_decls = {}
    iface_impls = {}
    func_refs = {}

    def record(bucket, caller_f, caller_n, callee_f, callee_n, line, kind):
        key = (caller_f, caller_n, callee_f, callee_n)
        if key not in bucket:
            bucket[key] = {
                "caller_file": caller_f,
                "caller_name": caller_n,
                "callee_file": callee_f,
                "callee_name": callee_n,
                "line": line,
                "kind": kind,
            }

    for cname, info in classes.items():
        cfile = resolve_class_file(cname)
        if not cfile:
            continue
        for m in info["methods"]:
            caller_name = clean_method_name(m["name"], cname)
            # Attribute anonymous inner class / Kotlin lambda methods (`invoke` in `Foo$bar$1`) to enclosing method
            if not caller_name or (info["enclosing_method"] and m["name"] in ("invoke", "run", "apply", "accept", "test", "call")):
                if info["enclosing_method"] and info["enclosing_method"][1]:
                    enc_name = clean_method_name(info["enclosing_method"][1], info["enclosing_method"][0])
                    if enc_name:
                        caller_name = enc_name
            if not caller_name:
                continue
            if m["synthetic"] and not m["name"].startswith("lambda$"):
                # Skip synthetic bridge / $default methods as callers (their target is already called)
                continue
            if language == "kotlin" and caller_name not in kt_declared_funs.get(cfile, set()):
                continue
            if m["name"].startswith("lambda$"):
                # Java lambda: `lambda$foo$0` -> attribute to `foo`
                parts = m["name"].split("$")
                if len(parts) >= 2 and parts[1]:
                    caller_name = parts[1]
                else:
                    continue

            for op, t_cls, t_raw_name, _t_desc in m["calls"]:
                if t_cls not in classes:
                    continue
                t_name = clean_method_name(t_raw_name, t_cls)
                if not t_name:
                    continue
                decl_cls = resolve_declaring_class(t_cls, t_raw_name) or resolve_declaring_class(t_cls, t_name)
                if not decl_cls:
                    continue
                tfile = resolve_class_file(decl_cls)
                if not tfile:
                    continue
                if language == "kotlin" and t_name not in kt_declared_funs.get(tfile, set()):
                    # Kotlin synthetic property getter/setter (`getName`, `isNullable`) — keep only in valid precision set
                    record(iface_impls, cfile, caller_name, tfile, t_name, m["line"], "kotlin_prop_accessor")
                    continue
                target_info = classes[decl_cls]
                is_iface_call = (op == 0xb9) or target_info["is_interface"]
                if is_iface_call:
                    record(iface_decls, cfile, caller_name, tfile, t_name, m["line"], "interface_decl")
                    # Also accept concrete implementors for Precision
                    stack = list(children_map.get(decl_cls, ()))
                    vis = set()
                    while stack:
                        sub = stack.pop()
                        if sub in vis:
                            continue
                        vis.add(sub)
                        if t_raw_name in cls_methods.get(sub, set()) or t_name in cls_methods.get(sub, set()):
                            sf = resolve_class_file(sub)
                            if sf:
                                record(iface_impls, cfile, caller_name, sf, t_name, m["line"], "interface_impl")
                        stack.extend(children_map.get(sub, ()))
                else:
                    record(direct_calls, cfile, caller_name, tfile, t_name, m["line"], "direct")
                    # Also allow subclasses overriding virtual methods for Precision
                    if op == 0xb6:
                        stack = list(children_map.get(decl_cls, ()))
                        vis = set()
                        while stack:
                            sub = stack.pop()
                            if sub in vis:
                                continue
                            vis.add(sub)
                            if t_raw_name in cls_methods.get(sub, set()):
                                sf = resolve_class_file(sub)
                                if sf:
                                    record(iface_impls, cfile, caller_name, sf, t_name, m["line"], "interface_impl")
                            stack.extend(children_map.get(sub, ()))

    out = {
        "repo": repo_dir.name,
        "language": language,
        "oracle_kind": f"{'kotlinc' if language == 'kotlin' else 'javac'}-bytecode",
        "prod_files": prod_files,
        "prod_funcs": sorted(prod_funcs, key=lambda x: (x["file"], x["line"])),
        "direct_calls": list(direct_calls.values()),
        "interface_decls": list(iface_decls.values()),
        "interface_impls": list(iface_impls.values()),
        "func_value_refs": list(func_refs.values()),
    }
    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_json.write_text(json.dumps(out, indent=2), encoding="utf-8")
    print(f"JVM Oracle ({language}/{out['repo']}): {len(out['prod_files'])} prod files | {len(out['prod_funcs'])} funcs | {len(out['direct_calls'])} direct calls | {len(out['interface_decls'])} iface decls | {len(out['interface_impls'])} iface impls")


if __name__ == "__main__":
    main()
