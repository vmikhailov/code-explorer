package main

import (
	"encoding/json"
	"fmt"
	"go/ast"
	"go/types"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"golang.org/x/tools/go/packages"
)

type FuncInfo struct {
	File string `json:"file"`
	Name string `json:"name"`
	Recv string `json:"recv"`
	Line int    `json:"line"`
}

type CallEdge struct {
	CallerFile string `json:"caller_file"`
	CallerName string `json:"caller_name"`
	CallerRecv string `json:"caller_recv"`
	CalleeFile string `json:"callee_file"`
	CalleeName string `json:"callee_name"`
	CalleeRecv string `json:"callee_recv"`
	Line       int    `json:"line"`
	Kind       string `json:"kind"` // "direct", "interface_decl", "interface_impl", "func_ref"
	InClosure  bool   `json:"in_closure"`
}

type OracleOutput struct {
	Repo             string     `json:"repo"`
	ProdFiles        []string   `json:"prod_files"`
	ProdFuncs        []FuncInfo `json:"prod_funcs"`
	DirectCalls      []CallEdge `json:"direct_calls"`
	InterfaceDecls   []CallEdge `json:"interface_decls"`
	InterfaceImpls   []CallEdge `json:"interface_impls"`
	FuncValueRefs    []CallEdge `json:"func_value_refs"`
}

func normRel(root, abs string) (string, bool) {
	rel, err := filepath.Rel(root, abs)
	if err != nil || strings.HasPrefix(rel, "..") {
		return "", false
	}
	rel = filepath.ToSlash(rel)
	if strings.HasSuffix(rel, "_test.go") || !strings.HasSuffix(rel, ".go") {
		return "", false
	}
	return rel, true
}

func recvTypeName(t types.Type) string {
	if t == nil {
		return ""
	}
	if ptr, ok := t.(*types.Pointer); ok {
		t = ptr.Elem()
	}
	if named, ok := t.(*types.Named); ok {
		return named.Obj().Name()
	}
	return ""
}

func main() {
	if len(os.Args) < 3 {
		fmt.Fprintf(os.Stderr, "usage: gin-oracle <repo_dir> <out_json>\n")
		os.Exit(2)
	}
	repoDir, err := filepath.Abs(os.Args[1])
	if err != nil {
		panic(err)
	}
	outPath := os.Args[2]

	cfg := &packages.Config{
		Dir:   repoDir,
		Mode:  packages.NeedName | packages.NeedFiles | packages.NeedCompiledGoFiles | packages.NeedImports | packages.NeedTypes | packages.NeedTypesInfo | packages.NeedSyntax,
		Tests: false,
	}
	pkgs, err := packages.Load(cfg, "./...")
	if err != nil {
		panic(err)
	}
	for _, p := range pkgs {
		if len(p.Errors) > 0 {
			fmt.Fprintf(os.Stderr, "pkg %s errors: %v\n", p.PkgPath, p.Errors)
		}
	}

	prodFilesSet := map[string]bool{}
	var prodFuncs []FuncInfo
	// Collect all concrete named types and their methods for interface-impl resolution
	var allNamedTypes []*types.Named
	seenNamed := map[*types.Named]bool{}

	for _, pkg := range pkgs {
		scope := pkg.Types.Scope()
		for _, name := range scope.Names() {
			obj := scope.Lookup(name)
			if tn, ok := obj.(*types.TypeName); ok {
				if named, ok := tn.Type().(*types.Named); ok && !seenNamed[named] {
					if _, ok := named.Underlying().(*types.Interface); !ok {
						seenNamed[named] = true
						allNamedTypes = append(allNamedTypes, named)
					}
				}
			}
		}
		for _, f := range pkg.Syntax {
			pos := pkg.Fset.Position(f.Pos())
			rel, ok := normRel(repoDir, pos.Filename)
			if !ok {
				continue
			}
			prodFilesSet[rel] = true
			for _, decl := range f.Decls {
				fnDecl, ok := decl.(*ast.FuncDecl)
				if !ok {
					continue
				}
				recv := ""
				if fnDecl.Recv != nil && len(fnDecl.Recv.List) > 0 {
					t := pkg.TypesInfo.TypeOf(fnDecl.Recv.List[0].Type)
					recv = recvTypeName(t)
				}
				prodFuncs = append(prodFuncs, FuncInfo{
					File: rel,
					Name: fnDecl.Name.Name,
					Recv: recv,
					Line: pkg.Fset.Position(fnDecl.Pos()).Line,
				})
			}
		}
	}

	// Cache concrete implementers of any interface type
	ifaceImplCache := map[*types.Interface][]*types.Named{}
	getImpls := func(iface *types.Interface) []*types.Named {
		if cached, ok := ifaceImplCache[iface]; ok {
			return cached
		}
		var impls []*types.Named
		for _, nt := range allNamedTypes {
			if types.Implements(nt, iface) || types.Implements(types.NewPointer(nt), iface) {
				impls = append(impls, nt)
			}
		}
		ifaceImplCache[iface] = impls
		return impls
	}

	directSet := map[string]CallEdge{}
	ifaceDeclSet := map[string]CallEdge{}
	ifaceImplSet := map[string]CallEdge{}
	funcRefSet := map[string]CallEdge{}

	edgeKey := func(e CallEdge) string {
		return e.CallerFile + "|" + e.CallerRecv + "|" + e.CallerName + "->" + e.CalleeFile + "|" + e.CalleeRecv + "|" + e.CalleeName
	}

	for _, pkg := range pkgs {
		for _, f := range pkg.Syntax {
			callerFile, ok := normRel(repoDir, pkg.Fset.Position(f.Pos()).Filename)
			if !ok {
				continue
			}
			for _, decl := range f.Decls {
				fnDecl, ok := decl.(*ast.FuncDecl)
				if !ok || fnDecl.Body == nil {
					continue
				}
				callerName := fnDecl.Name.Name
				callerRecv := ""
				if fnDecl.Recv != nil && len(fnDecl.Recv.List) > 0 {
					callerRecv = recvTypeName(pkg.TypesInfo.TypeOf(fnDecl.Recv.List[0].Type))
				}

				callNodes := map[ast.Node]bool{}
				closureDepth := 0
				var walk func(n ast.Node)
				walk = func(n ast.Node) {
					if n == nil {
						return
					}
					if fl, ok := n.(*ast.FuncLit); ok {
						closureDepth++
						ast.Inspect(fl.Body, func(inner ast.Node) bool {
							if inner == fl.Body {
								return true
							}
							return true
						})
						// Walk body with closureDepth incremented
						for _, stmt := range fl.Body.List {
							walk(stmt)
						}
						closureDepth--
						return
					}
					if call, ok := n.(*ast.CallExpr); ok {
						var targetIdent *ast.Ident
						switch fun := call.Fun.(type) {
						case *ast.Ident:
							targetIdent = fun
						case *ast.SelectorExpr:
							targetIdent = fun.Sel
						}
						if targetIdent != nil {
							callNodes[targetIdent] = true
							if obj := pkg.TypesInfo.Uses[targetIdent]; obj != nil {
								if calleeFn, ok := obj.(*types.Func); ok {
									calleePos := pkg.Fset.Position(calleeFn.Pos())
									if calleeFile, ok := normRel(repoDir, calleePos.Filename); ok {
										sig := calleeFn.Type().(*types.Signature)
										calleeRecv := ""
										isIface := false
										var ifaceType *types.Interface
										if sig.Recv() != nil {
											calleeRecv = recvTypeName(sig.Recv().Type())
											if iv, ok := sig.Recv().Type().Underlying().(*types.Interface); ok {
												isIface = true
												ifaceType = iv
											}
										}
										line := pkg.Fset.Position(call.Pos()).Line
										e := CallEdge{
											CallerFile: callerFile,
											CallerName: callerName,
											CallerRecv: callerRecv,
											CalleeFile: calleeFile,
											CalleeName: calleeFn.Name(),
											CalleeRecv: calleeRecv,
											Line:       line,
											InClosure:  closureDepth > 0,
										}
										if isIface {
											e.Kind = "interface_decl"
											ifaceDeclSet[edgeKey(e)] = e
											for _, impl := range getImpls(ifaceType) {
												objM, _, _ := types.LookupFieldOrMethod(impl, true, impl.Obj().Pkg(), calleeFn.Name())
												if implFn, ok := objM.(*types.Func); ok {
													if implFile, ok := normRel(repoDir, pkg.Fset.Position(implFn.Pos()).Filename); ok {
														ie := CallEdge{
															CallerFile: callerFile,
															CallerName: callerName,
															CallerRecv: callerRecv,
															CalleeFile: implFile,
															CalleeName: implFn.Name(),
															CalleeRecv: impl.Obj().Name(),
															Line:       line,
															Kind:       "interface_impl",
															InClosure:  closureDepth > 0,
														}
														ifaceImplSet[edgeKey(ie)] = ie
													}
												}
											}
										} else {
											e.Kind = "direct"
											directSet[edgeKey(e)] = e
										}
									}
								}
							}
						}
					}
					// Recurse children
					ast.Inspect(n, func(child ast.Node) bool {
						if child == n || child == nil {
							return true
						}
						walk(child)
						return false
					})
				}
				for _, stmt := range fnDecl.Body.List {
					walk(stmt)
				}

				// Second pass: collect non-call function-value references (callbacks, middleware refs)
				ast.Inspect(fnDecl.Body, func(n ast.Node) bool {
					ident, ok := n.(*ast.Ident)
					if !ok || callNodes[ident] {
						return true
					}
					if obj := pkg.TypesInfo.Uses[ident]; obj != nil {
						if calleeFn, ok := obj.(*types.Func); ok {
							if calleeFile, ok := normRel(repoDir, pkg.Fset.Position(calleeFn.Pos()).Filename); ok {
								sig := calleeFn.Type().(*types.Signature)
								calleeRecv := ""
								if sig.Recv() != nil {
									calleeRecv = recvTypeName(sig.Recv().Type())
								}
								e := CallEdge{
									CallerFile: callerFile,
									CallerName: callerName,
									CallerRecv: callerRecv,
									CalleeFile: calleeFile,
									CalleeName: calleeFn.Name(),
									CalleeRecv: calleeRecv,
									Line:       pkg.Fset.Position(ident.Pos()).Line,
									Kind:       "func_ref",
								}
								funcRefSet[edgeKey(e)] = e
							}
						}
					}
					return true
				})
			}
		}
	}

	toSorted := func(m map[string]CallEdge) []CallEdge {
		keys := make([]string, 0, len(m))
		for k := range m {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		out := make([]CallEdge, 0, len(keys))
		for _, k := range keys {
			out = append(out, m[k])
		}
		return out
	}

	files := make([]string, 0, len(prodFilesSet))
	for f := range prodFilesSet {
		files = append(files, f)
	}
	sort.Strings(files)

	out := OracleOutput{
		Repo:           filepath.Base(repoDir),
		ProdFiles:      files,
		ProdFuncs:      prodFuncs,
		DirectCalls:    toSorted(directSet),
		InterfaceDecls: toSorted(ifaceDeclSet),
		InterfaceImpls: toSorted(ifaceImplSet),
		FuncValueRefs:  toSorted(funcRefSet),
	}

	data, err := json.MarshalIndent(out, "", "  ")
	if err != nil {
		panic(err)
	}
	if err := os.WriteFile(outPath, data, 0644); err != nil {
		panic(err)
	}
	fmt.Printf("gin-oracle: %d prod files, %d prod funcs, %d direct calls, %d iface decls, %d iface impls, %d func refs\n",
		len(out.ProdFiles), len(out.ProdFuncs), len(out.DirectCalls), len(out.InterfaceDecls), len(out.InterfaceImpls), len(out.FuncValueRefs))
}
