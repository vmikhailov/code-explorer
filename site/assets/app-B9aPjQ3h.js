(function(){const y=document.createElement("link").relList;if(y&&y.supports&&y.supports("modulepreload"))return;for(const B of document.querySelectorAll('link[rel="modulepreload"]'))L(B);new MutationObserver(B=>{for(const I of B)if(I.type==="childList")for(const O of I.addedNodes)O.tagName==="LINK"&&O.rel==="modulepreload"&&L(O)}).observe(document,{childList:!0,subtree:!0});function m(B){const I={};return B.integrity&&(I.integrity=B.integrity),B.referrerPolicy&&(I.referrerPolicy=B.referrerPolicy),B.crossOrigin==="use-credentials"?I.credentials="include":B.crossOrigin==="anonymous"?I.credentials="omit":I.credentials="same-origin",I}function L(B){if(B.ep)return;B.ep=!0;const I=m(B);fetch(B.href,I)}})();var Hi={exports:{}},gs={},Wi={exports:{}},Re={};/**
 * @license React
 * react.production.min.js
 *
 * Copyright (c) Facebook, Inc. and its affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */var cd;function eu(){if(cd)return Re;cd=1;var c=Symbol.for("react.element"),y=Symbol.for("react.portal"),m=Symbol.for("react.fragment"),L=Symbol.for("react.strict_mode"),B=Symbol.for("react.profiler"),I=Symbol.for("react.provider"),O=Symbol.for("react.context"),ee=Symbol.for("react.forward_ref"),z=Symbol.for("react.suspense"),Z=Symbol.for("react.memo"),ae=Symbol.for("react.lazy"),ie=Symbol.iterator;function Se(h){return h===null||typeof h!="object"?null:(h=ie&&h[ie]||h["@@iterator"],typeof h=="function"?h:null)}var q={isMounted:function(){return!1},enqueueForceUpdate:function(){},enqueueReplaceState:function(){},enqueueSetState:function(){}},S=Object.assign,ue={};function Te(h,T,se){this.props=h,this.context=T,this.refs=ue,this.updater=se||q}Te.prototype.isReactComponent={},Te.prototype.setState=function(h,T){if(typeof h!="object"&&typeof h!="function"&&h!=null)throw Error("setState(...): takes an object of state variables to update or a function which returns an object of state variables.");this.updater.enqueueSetState(this,h,T,"setState")},Te.prototype.forceUpdate=function(h){this.updater.enqueueForceUpdate(this,h,"forceUpdate")};function Ae(){}Ae.prototype=Te.prototype;function gt(h,T,se){this.props=h,this.context=T,this.refs=ue,this.updater=se||q}var Me=gt.prototype=new Ae;Me.constructor=gt,S(Me,Te.prototype),Me.isPureReactComponent=!0;var F=Array.isArray,Q=Object.prototype.hasOwnProperty,le={current:null},ce={key:!0,ref:!0,__self:!0,__source:!0};function xe(h,T,se){var ve,oe={},Ie=null,Ce=null;if(T!=null)for(ve in T.ref!==void 0&&(Ce=T.ref),T.key!==void 0&&(Ie=""+T.key),T)Q.call(T,ve)&&!ce.hasOwnProperty(ve)&&(oe[ve]=T[ve]);var Pe=arguments.length-2;if(Pe===1)oe.children=se;else if(1<Pe){for(var Xe=Array(Pe),Pt=0;Pt<Pe;Pt++)Xe[Pt]=arguments[Pt+2];oe.children=Xe}if(h&&h.defaultProps)for(ve in Pe=h.defaultProps,Pe)oe[ve]===void 0&&(oe[ve]=Pe[ve]);return{$$typeof:c,type:h,key:Ie,ref:Ce,props:oe,_owner:le.current}}function Ee(h,T){return{$$typeof:c,type:h.type,key:T,ref:h.ref,props:h.props,_owner:h._owner}}function Ne(h){return typeof h=="object"&&h!==null&&h.$$typeof===c}function Ge(h){var T={"=":"=0",":":"=2"};return"$"+h.replace(/[=:]/g,function(se){return T[se]})}var st=/\/+/g;function te(h,T){return typeof h=="object"&&h!==null&&h.key!=null?Ge(""+h.key):T.toString(36)}function x(h,T,se,ve,oe){var Ie=typeof h;(Ie==="undefined"||Ie==="boolean")&&(h=null);var Ce=!1;if(h===null)Ce=!0;else switch(Ie){case"string":case"number":Ce=!0;break;case"object":switch(h.$$typeof){case c:case y:Ce=!0}}if(Ce)return Ce=h,oe=oe(Ce),h=ve===""?"."+te(Ce,0):ve,F(oe)?(se="",h!=null&&(se=h.replace(st,"$&/")+"/"),x(oe,T,se,"",function(Pt){return Pt})):oe!=null&&(Ne(oe)&&(oe=Ee(oe,se+(!oe.key||Ce&&Ce.key===oe.key?"":(""+oe.key).replace(st,"$&/")+"/")+h)),T.push(oe)),1;if(Ce=0,ve=ve===""?".":ve+":",F(h))for(var Pe=0;Pe<h.length;Pe++){Ie=h[Pe];var Xe=ve+te(Ie,Pe);Ce+=x(Ie,T,se,Xe,oe)}else if(Xe=Se(h),typeof Xe=="function")for(h=Xe.call(h),Pe=0;!(Ie=h.next()).done;)Ie=Ie.value,Xe=ve+te(Ie,Pe++),Ce+=x(Ie,T,se,Xe,oe);else if(Ie==="object")throw T=String(h),Error("Objects are not valid as a React child (found: "+(T==="[object Object]"?"object with keys {"+Object.keys(h).join(", ")+"}":T)+"). If you meant to render a collection of children, use an array instead.");return Ce}function ke(h,T,se){if(h==null)return h;var ve=[],oe=0;return x(h,ve,"","",function(Ie){return T.call(se,Ie,oe++)}),ve}function Oe(h){if(h._status===-1){var T=h._result;T=T(),T.then(function(se){(h._status===0||h._status===-1)&&(h._status=1,h._result=se)},function(se){(h._status===0||h._status===-1)&&(h._status=2,h._result=se)}),h._status===-1&&(h._status=0,h._result=T)}if(h._status===1)return h._result.default;throw h._result}var Be={current:null},j={transition:null},de={ReactCurrentDispatcher:Be,ReactCurrentBatchConfig:j,ReactCurrentOwner:le};function R(){throw Error("act(...) is not supported in production builds of React.")}return Re.Children={map:ke,forEach:function(h,T,se){ke(h,function(){T.apply(this,arguments)},se)},count:function(h){var T=0;return ke(h,function(){T++}),T},toArray:function(h){return ke(h,function(T){return T})||[]},only:function(h){if(!Ne(h))throw Error("React.Children.only expected to receive a single React element child.");return h}},Re.Component=Te,Re.Fragment=m,Re.Profiler=B,Re.PureComponent=gt,Re.StrictMode=L,Re.Suspense=z,Re.__SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED=de,Re.act=R,Re.cloneElement=function(h,T,se){if(h==null)throw Error("React.cloneElement(...): The argument must be a React element, but you passed "+h+".");var ve=S({},h.props),oe=h.key,Ie=h.ref,Ce=h._owner;if(T!=null){if(T.ref!==void 0&&(Ie=T.ref,Ce=le.current),T.key!==void 0&&(oe=""+T.key),h.type&&h.type.defaultProps)var Pe=h.type.defaultProps;for(Xe in T)Q.call(T,Xe)&&!ce.hasOwnProperty(Xe)&&(ve[Xe]=T[Xe]===void 0&&Pe!==void 0?Pe[Xe]:T[Xe])}var Xe=arguments.length-2;if(Xe===1)ve.children=se;else if(1<Xe){Pe=Array(Xe);for(var Pt=0;Pt<Xe;Pt++)Pe[Pt]=arguments[Pt+2];ve.children=Pe}return{$$typeof:c,type:h.type,key:oe,ref:Ie,props:ve,_owner:Ce}},Re.createContext=function(h){return h={$$typeof:O,_currentValue:h,_currentValue2:h,_threadCount:0,Provider:null,Consumer:null,_defaultValue:null,_globalName:null},h.Provider={$$typeof:I,_context:h},h.Consumer=h},Re.createElement=xe,Re.createFactory=function(h){var T=xe.bind(null,h);return T.type=h,T},Re.createRef=function(){return{current:null}},Re.forwardRef=function(h){return{$$typeof:ee,render:h}},Re.isValidElement=Ne,Re.lazy=function(h){return{$$typeof:ae,_payload:{_status:-1,_result:h},_init:Oe}},Re.memo=function(h,T){return{$$typeof:Z,type:h,compare:T===void 0?null:T}},Re.startTransition=function(h){var T=j.transition;j.transition={};try{h()}finally{j.transition=T}},Re.unstable_act=R,Re.useCallback=function(h,T){return Be.current.useCallback(h,T)},Re.useContext=function(h){return Be.current.useContext(h)},Re.useDebugValue=function(){},Re.useDeferredValue=function(h){return Be.current.useDeferredValue(h)},Re.useEffect=function(h,T){return Be.current.useEffect(h,T)},Re.useId=function(){return Be.current.useId()},Re.useImperativeHandle=function(h,T,se){return Be.current.useImperativeHandle(h,T,se)},Re.useInsertionEffect=function(h,T){return Be.current.useInsertionEffect(h,T)},Re.useLayoutEffect=function(h,T){return Be.current.useLayoutEffect(h,T)},Re.useMemo=function(h,T){return Be.current.useMemo(h,T)},Re.useReducer=function(h,T,se){return Be.current.useReducer(h,T,se)},Re.useRef=function(h){return Be.current.useRef(h)},Re.useState=function(h){return Be.current.useState(h)},Re.useSyncExternalStore=function(h,T,se){return Be.current.useSyncExternalStore(h,T,se)},Re.useTransition=function(){return Be.current.useTransition()},Re.version="18.3.1",Re}var dd;function Xi(){return dd||(dd=1,Wi.exports=eu()),Wi.exports}/**
 * @license React
 * react-jsx-runtime.production.min.js
 *
 * Copyright (c) Facebook, Inc. and its affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */var pd;function tu(){if(pd)return gs;pd=1;var c=Xi(),y=Symbol.for("react.element"),m=Symbol.for("react.fragment"),L=Object.prototype.hasOwnProperty,B=c.__SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED.ReactCurrentOwner,I={key:!0,ref:!0,__self:!0,__source:!0};function O(ee,z,Z){var ae,ie={},Se=null,q=null;Z!==void 0&&(Se=""+Z),z.key!==void 0&&(Se=""+z.key),z.ref!==void 0&&(q=z.ref);for(ae in z)L.call(z,ae)&&!I.hasOwnProperty(ae)&&(ie[ae]=z[ae]);if(ee&&ee.defaultProps)for(ae in z=ee.defaultProps,z)ie[ae]===void 0&&(ie[ae]=z[ae]);return{$$typeof:y,type:ee,key:Se,ref:q,props:ie,_owner:B.current}}return gs.Fragment=m,gs.jsx=O,gs.jsxs=O,gs}var ud;function nu(){return ud||(ud=1,Hi.exports=tu()),Hi.exports}var i=nu(),vo={},Ui={exports:{}},an={},qi={exports:{}},Qi={};/**
 * @license React
 * scheduler.production.min.js
 *
 * Copyright (c) Facebook, Inc. and its affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */var md;function au(){return md||(md=1,(function(c){function y(j,de){var R=j.length;j.push(de);e:for(;0<R;){var h=R-1>>>1,T=j[h];if(0<B(T,de))j[h]=de,j[R]=T,R=h;else break e}}function m(j){return j.length===0?null:j[0]}function L(j){if(j.length===0)return null;var de=j[0],R=j.pop();if(R!==de){j[0]=R;e:for(var h=0,T=j.length,se=T>>>1;h<se;){var ve=2*(h+1)-1,oe=j[ve],Ie=ve+1,Ce=j[Ie];if(0>B(oe,R))Ie<T&&0>B(Ce,oe)?(j[h]=Ce,j[Ie]=R,h=Ie):(j[h]=oe,j[ve]=R,h=ve);else if(Ie<T&&0>B(Ce,R))j[h]=Ce,j[Ie]=R,h=Ie;else break e}}return de}function B(j,de){var R=j.sortIndex-de.sortIndex;return R!==0?R:j.id-de.id}if(typeof performance=="object"&&typeof performance.now=="function"){var I=performance;c.unstable_now=function(){return I.now()}}else{var O=Date,ee=O.now();c.unstable_now=function(){return O.now()-ee}}var z=[],Z=[],ae=1,ie=null,Se=3,q=!1,S=!1,ue=!1,Te=typeof setTimeout=="function"?setTimeout:null,Ae=typeof clearTimeout=="function"?clearTimeout:null,gt=typeof setImmediate<"u"?setImmediate:null;typeof navigator<"u"&&navigator.scheduling!==void 0&&navigator.scheduling.isInputPending!==void 0&&navigator.scheduling.isInputPending.bind(navigator.scheduling);function Me(j){for(var de=m(Z);de!==null;){if(de.callback===null)L(Z);else if(de.startTime<=j)L(Z),de.sortIndex=de.expirationTime,y(z,de);else break;de=m(Z)}}function F(j){if(ue=!1,Me(j),!S)if(m(z)!==null)S=!0,Oe(Q);else{var de=m(Z);de!==null&&Be(F,de.startTime-j)}}function Q(j,de){S=!1,ue&&(ue=!1,Ae(xe),xe=-1),q=!0;var R=Se;try{for(Me(de),ie=m(z);ie!==null&&(!(ie.expirationTime>de)||j&&!Ge());){var h=ie.callback;if(typeof h=="function"){ie.callback=null,Se=ie.priorityLevel;var T=h(ie.expirationTime<=de);de=c.unstable_now(),typeof T=="function"?ie.callback=T:ie===m(z)&&L(z),Me(de)}else L(z);ie=m(z)}if(ie!==null)var se=!0;else{var ve=m(Z);ve!==null&&Be(F,ve.startTime-de),se=!1}return se}finally{ie=null,Se=R,q=!1}}var le=!1,ce=null,xe=-1,Ee=5,Ne=-1;function Ge(){return!(c.unstable_now()-Ne<Ee)}function st(){if(ce!==null){var j=c.unstable_now();Ne=j;var de=!0;try{de=ce(!0,j)}finally{de?te():(le=!1,ce=null)}}else le=!1}var te;if(typeof gt=="function")te=function(){gt(st)};else if(typeof MessageChannel<"u"){var x=new MessageChannel,ke=x.port2;x.port1.onmessage=st,te=function(){ke.postMessage(null)}}else te=function(){Te(st,0)};function Oe(j){ce=j,le||(le=!0,te())}function Be(j,de){xe=Te(function(){j(c.unstable_now())},de)}c.unstable_IdlePriority=5,c.unstable_ImmediatePriority=1,c.unstable_LowPriority=4,c.unstable_NormalPriority=3,c.unstable_Profiling=null,c.unstable_UserBlockingPriority=2,c.unstable_cancelCallback=function(j){j.callback=null},c.unstable_continueExecution=function(){S||q||(S=!0,Oe(Q))},c.unstable_forceFrameRate=function(j){0>j||125<j?console.error("forceFrameRate takes a positive int between 0 and 125, forcing frame rates higher than 125 fps is not supported"):Ee=0<j?Math.floor(1e3/j):5},c.unstable_getCurrentPriorityLevel=function(){return Se},c.unstable_getFirstCallbackNode=function(){return m(z)},c.unstable_next=function(j){switch(Se){case 1:case 2:case 3:var de=3;break;default:de=Se}var R=Se;Se=de;try{return j()}finally{Se=R}},c.unstable_pauseExecution=function(){},c.unstable_requestPaint=function(){},c.unstable_runWithPriority=function(j,de){switch(j){case 1:case 2:case 3:case 4:case 5:break;default:j=3}var R=Se;Se=j;try{return de()}finally{Se=R}},c.unstable_scheduleCallback=function(j,de,R){var h=c.unstable_now();switch(typeof R=="object"&&R!==null?(R=R.delay,R=typeof R=="number"&&0<R?h+R:h):R=h,j){case 1:var T=-1;break;case 2:T=250;break;case 5:T=1073741823;break;case 4:T=1e4;break;default:T=5e3}return T=R+T,j={id:ae++,callback:de,priorityLevel:j,startTime:R,expirationTime:T,sortIndex:-1},R>h?(j.sortIndex=R,y(Z,j),m(z)===null&&j===m(Z)&&(ue?(Ae(xe),xe=-1):ue=!0,Be(F,R-h))):(j.sortIndex=T,y(z,j),S||q||(S=!0,Oe(Q))),j},c.unstable_shouldYield=Ge,c.unstable_wrapCallback=function(j){var de=Se;return function(){var R=Se;Se=de;try{return j.apply(this,arguments)}finally{Se=R}}}})(Qi)),Qi}var hd;function ru(){return hd||(hd=1,qi.exports=au()),qi.exports}/**
 * @license React
 * react-dom.production.min.js
 *
 * Copyright (c) Facebook, Inc. and its affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */var gd;function su(){if(gd)return an;gd=1;var c=Xi(),y=ru();function m(e){for(var t="https://reactjs.org/docs/error-decoder.html?invariant="+e,n=1;n<arguments.length;n++)t+="&args[]="+encodeURIComponent(arguments[n]);return"Minified React error #"+e+"; visit "+t+" for the full message or use the non-minified dev environment for full errors and additional helpful warnings."}var L=new Set,B={};function I(e,t){O(e,t),O(e+"Capture",t)}function O(e,t){for(B[e]=t,e=0;e<t.length;e++)L.add(t[e])}var ee=!(typeof window>"u"||typeof window.document>"u"||typeof window.document.createElement>"u"),z=Object.prototype.hasOwnProperty,Z=/^[:A-Z_a-z\u00C0-\u00D6\u00D8-\u00F6\u00F8-\u02FF\u0370-\u037D\u037F-\u1FFF\u200C-\u200D\u2070-\u218F\u2C00-\u2FEF\u3001-\uD7FF\uF900-\uFDCF\uFDF0-\uFFFD][:A-Z_a-z\u00C0-\u00D6\u00D8-\u00F6\u00F8-\u02FF\u0370-\u037D\u037F-\u1FFF\u200C-\u200D\u2070-\u218F\u2C00-\u2FEF\u3001-\uD7FF\uF900-\uFDCF\uFDF0-\uFFFD\-.0-9\u00B7\u0300-\u036F\u203F-\u2040]*$/,ae={},ie={};function Se(e){return z.call(ie,e)?!0:z.call(ae,e)?!1:Z.test(e)?ie[e]=!0:(ae[e]=!0,!1)}function q(e,t,n,a){if(n!==null&&n.type===0)return!1;switch(typeof t){case"function":case"symbol":return!0;case"boolean":return a?!1:n!==null?!n.acceptsBooleans:(e=e.toLowerCase().slice(0,5),e!=="data-"&&e!=="aria-");default:return!1}}function S(e,t,n,a){if(t===null||typeof t>"u"||q(e,t,n,a))return!0;if(a)return!1;if(n!==null)switch(n.type){case 3:return!t;case 4:return t===!1;case 5:return isNaN(t);case 6:return isNaN(t)||1>t}return!1}function ue(e,t,n,a,r,s,l){this.acceptsBooleans=t===2||t===3||t===4,this.attributeName=a,this.attributeNamespace=r,this.mustUseProperty=n,this.propertyName=e,this.type=t,this.sanitizeURL=s,this.removeEmptyString=l}var Te={};"children dangerouslySetInnerHTML defaultValue defaultChecked innerHTML suppressContentEditableWarning suppressHydrationWarning style".split(" ").forEach(function(e){Te[e]=new ue(e,0,!1,e,null,!1,!1)}),[["acceptCharset","accept-charset"],["className","class"],["htmlFor","for"],["httpEquiv","http-equiv"]].forEach(function(e){var t=e[0];Te[t]=new ue(t,1,!1,e[1],null,!1,!1)}),["contentEditable","draggable","spellCheck","value"].forEach(function(e){Te[e]=new ue(e,2,!1,e.toLowerCase(),null,!1,!1)}),["autoReverse","externalResourcesRequired","focusable","preserveAlpha"].forEach(function(e){Te[e]=new ue(e,2,!1,e,null,!1,!1)}),"allowFullScreen async autoFocus autoPlay controls default defer disabled disablePictureInPicture disableRemotePlayback formNoValidate hidden loop noModule noValidate open playsInline readOnly required reversed scoped seamless itemScope".split(" ").forEach(function(e){Te[e]=new ue(e,3,!1,e.toLowerCase(),null,!1,!1)}),["checked","multiple","muted","selected"].forEach(function(e){Te[e]=new ue(e,3,!0,e,null,!1,!1)}),["capture","download"].forEach(function(e){Te[e]=new ue(e,4,!1,e,null,!1,!1)}),["cols","rows","size","span"].forEach(function(e){Te[e]=new ue(e,6,!1,e,null,!1,!1)}),["rowSpan","start"].forEach(function(e){Te[e]=new ue(e,5,!1,e.toLowerCase(),null,!1,!1)});var Ae=/[\-:]([a-z])/g;function gt(e){return e[1].toUpperCase()}"accent-height alignment-baseline arabic-form baseline-shift cap-height clip-path clip-rule color-interpolation color-interpolation-filters color-profile color-rendering dominant-baseline enable-background fill-opacity fill-rule flood-color flood-opacity font-family font-size font-size-adjust font-stretch font-style font-variant font-weight glyph-name glyph-orientation-horizontal glyph-orientation-vertical horiz-adv-x horiz-origin-x image-rendering letter-spacing lighting-color marker-end marker-mid marker-start overline-position overline-thickness paint-order panose-1 pointer-events rendering-intent shape-rendering stop-color stop-opacity strikethrough-position strikethrough-thickness stroke-dasharray stroke-dashoffset stroke-linecap stroke-linejoin stroke-miterlimit stroke-opacity stroke-width text-anchor text-decoration text-rendering underline-position underline-thickness unicode-bidi unicode-range units-per-em v-alphabetic v-hanging v-ideographic v-mathematical vector-effect vert-adv-y vert-origin-x vert-origin-y word-spacing writing-mode xmlns:xlink x-height".split(" ").forEach(function(e){var t=e.replace(Ae,gt);Te[t]=new ue(t,1,!1,e,null,!1,!1)}),"xlink:actuate xlink:arcrole xlink:role xlink:show xlink:title xlink:type".split(" ").forEach(function(e){var t=e.replace(Ae,gt);Te[t]=new ue(t,1,!1,e,"http://www.w3.org/1999/xlink",!1,!1)}),["xml:base","xml:lang","xml:space"].forEach(function(e){var t=e.replace(Ae,gt);Te[t]=new ue(t,1,!1,e,"http://www.w3.org/XML/1998/namespace",!1,!1)}),["tabIndex","crossOrigin"].forEach(function(e){Te[e]=new ue(e,1,!1,e.toLowerCase(),null,!1,!1)}),Te.xlinkHref=new ue("xlinkHref",1,!1,"xlink:href","http://www.w3.org/1999/xlink",!0,!1),["src","href","action","formAction"].forEach(function(e){Te[e]=new ue(e,1,!1,e.toLowerCase(),null,!0,!0)});function Me(e,t,n,a){var r=Te.hasOwnProperty(t)?Te[t]:null;(r!==null?r.type!==0:a||!(2<t.length)||t[0]!=="o"&&t[0]!=="O"||t[1]!=="n"&&t[1]!=="N")&&(S(t,n,r,a)&&(n=null),a||r===null?Se(t)&&(n===null?e.removeAttribute(t):e.setAttribute(t,""+n)):r.mustUseProperty?e[r.propertyName]=n===null?r.type===3?!1:"":n:(t=r.attributeName,a=r.attributeNamespace,n===null?e.removeAttribute(t):(r=r.type,n=r===3||r===4&&n===!0?"":""+n,a?e.setAttributeNS(a,t,n):e.setAttribute(t,n))))}var F=c.__SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED,Q=Symbol.for("react.element"),le=Symbol.for("react.portal"),ce=Symbol.for("react.fragment"),xe=Symbol.for("react.strict_mode"),Ee=Symbol.for("react.profiler"),Ne=Symbol.for("react.provider"),Ge=Symbol.for("react.context"),st=Symbol.for("react.forward_ref"),te=Symbol.for("react.suspense"),x=Symbol.for("react.suspense_list"),ke=Symbol.for("react.memo"),Oe=Symbol.for("react.lazy"),Be=Symbol.for("react.offscreen"),j=Symbol.iterator;function de(e){return e===null||typeof e!="object"?null:(e=j&&e[j]||e["@@iterator"],typeof e=="function"?e:null)}var R=Object.assign,h;function T(e){if(h===void 0)try{throw Error()}catch(n){var t=n.stack.trim().match(/\n( *(at )?)/);h=t&&t[1]||""}return`
`+h+e}var se=!1;function ve(e,t){if(!e||se)return"";se=!0;var n=Error.prepareStackTrace;Error.prepareStackTrace=void 0;try{if(t)if(t=function(){throw Error()},Object.defineProperty(t.prototype,"props",{set:function(){throw Error()}}),typeof Reflect=="object"&&Reflect.construct){try{Reflect.construct(t,[])}catch(w){var a=w}Reflect.construct(e,[],t)}else{try{t.call()}catch(w){a=w}e.call(t.prototype)}else{try{throw Error()}catch(w){a=w}e()}}catch(w){if(w&&a&&typeof w.stack=="string"){for(var r=w.stack.split(`
`),s=a.stack.split(`
`),l=r.length-1,d=s.length-1;1<=l&&0<=d&&r[l]!==s[d];)d--;for(;1<=l&&0<=d;l--,d--)if(r[l]!==s[d]){if(l!==1||d!==1)do if(l--,d--,0>d||r[l]!==s[d]){var u=`
`+r[l].replace(" at new "," at ");return e.displayName&&u.includes("<anonymous>")&&(u=u.replace("<anonymous>",e.displayName)),u}while(1<=l&&0<=d);break}}}finally{se=!1,Error.prepareStackTrace=n}return(e=e?e.displayName||e.name:"")?T(e):""}function oe(e){switch(e.tag){case 5:return T(e.type);case 16:return T("Lazy");case 13:return T("Suspense");case 19:return T("SuspenseList");case 0:case 2:case 15:return e=ve(e.type,!1),e;case 11:return e=ve(e.type.render,!1),e;case 1:return e=ve(e.type,!0),e;default:return""}}function Ie(e){if(e==null)return null;if(typeof e=="function")return e.displayName||e.name||null;if(typeof e=="string")return e;switch(e){case ce:return"Fragment";case le:return"Portal";case Ee:return"Profiler";case xe:return"StrictMode";case te:return"Suspense";case x:return"SuspenseList"}if(typeof e=="object")switch(e.$$typeof){case Ge:return(e.displayName||"Context")+".Consumer";case Ne:return(e._context.displayName||"Context")+".Provider";case st:var t=e.render;return e=e.displayName,e||(e=t.displayName||t.name||"",e=e!==""?"ForwardRef("+e+")":"ForwardRef"),e;case ke:return t=e.displayName||null,t!==null?t:Ie(e.type)||"Memo";case Oe:t=e._payload,e=e._init;try{return Ie(e(t))}catch{}}return null}function Ce(e){var t=e.type;switch(e.tag){case 24:return"Cache";case 9:return(t.displayName||"Context")+".Consumer";case 10:return(t._context.displayName||"Context")+".Provider";case 18:return"DehydratedFragment";case 11:return e=t.render,e=e.displayName||e.name||"",t.displayName||(e!==""?"ForwardRef("+e+")":"ForwardRef");case 7:return"Fragment";case 5:return t;case 4:return"Portal";case 3:return"Root";case 6:return"Text";case 16:return Ie(t);case 8:return t===xe?"StrictMode":"Mode";case 22:return"Offscreen";case 12:return"Profiler";case 21:return"Scope";case 13:return"Suspense";case 19:return"SuspenseList";case 25:return"TracingMarker";case 1:case 0:case 17:case 2:case 14:case 15:if(typeof t=="function")return t.displayName||t.name||null;if(typeof t=="string")return t}return null}function Pe(e){switch(typeof e){case"boolean":case"number":case"string":case"undefined":return e;case"object":return e;default:return""}}function Xe(e){var t=e.type;return(e=e.nodeName)&&e.toLowerCase()==="input"&&(t==="checkbox"||t==="radio")}function Pt(e){var t=Xe(e)?"checked":"value",n=Object.getOwnPropertyDescriptor(e.constructor.prototype,t),a=""+e[t];if(!e.hasOwnProperty(t)&&typeof n<"u"&&typeof n.get=="function"&&typeof n.set=="function"){var r=n.get,s=n.set;return Object.defineProperty(e,t,{configurable:!0,get:function(){return r.call(this)},set:function(l){a=""+l,s.call(this,l)}}),Object.defineProperty(e,t,{enumerable:n.enumerable}),{getValue:function(){return a},setValue:function(l){a=""+l},stopTracking:function(){e._valueTracker=null,delete e[t]}}}}function Gn(e){e._valueTracker||(e._valueTracker=Pt(e))}function Pr(e){if(!e)return!1;var t=e._valueTracker;if(!t)return!0;var n=t.getValue(),a="";return e&&(a=Xe(e)?e.checked?"true":"false":e.value),e=a,e!==n?(t.setValue(e),!0):!1}function Hn(e){if(e=e||(typeof document<"u"?document:void 0),typeof e>"u")return null;try{return e.activeElement||e.body}catch{return e.body}}function Mr(e,t){var n=t.checked;return R({},t,{defaultChecked:void 0,defaultValue:void 0,value:void 0,checked:n??e._wrapperState.initialChecked})}function bs(e,t){var n=t.defaultValue==null?"":t.defaultValue,a=t.checked!=null?t.checked:t.defaultChecked;n=Pe(t.value!=null?t.value:n),e._wrapperState={initialChecked:a,initialValue:n,controlled:t.type==="checkbox"||t.type==="radio"?t.checked!=null:t.value!=null}}function Ja(e,t){t=t.checked,t!=null&&Me(e,"checked",t,!1)}function Ea(e,t){Ja(e,t);var n=Pe(t.value),a=t.type;if(n!=null)a==="number"?(n===0&&e.value===""||e.value!=n)&&(e.value=""+n):e.value!==""+n&&(e.value=""+n);else if(a==="submit"||a==="reset"){e.removeAttribute("value");return}t.hasOwnProperty("value")?Dr(e,t.type,n):t.hasOwnProperty("defaultValue")&&Dr(e,t.type,Pe(t.defaultValue)),t.checked==null&&t.defaultChecked!=null&&(e.defaultChecked=!!t.defaultChecked)}function _a(e,t,n){if(t.hasOwnProperty("value")||t.hasOwnProperty("defaultValue")){var a=t.type;if(!(a!=="submit"&&a!=="reset"||t.value!==void 0&&t.value!==null))return;t=""+e._wrapperState.initialValue,n||t===e.value||(e.value=t),e.defaultValue=t}n=e.name,n!==""&&(e.name=""),e.defaultChecked=!!e._wrapperState.initialChecked,n!==""&&(e.name=n)}function Dr(e,t,n){(t!=="number"||Hn(e.ownerDocument)!==e)&&(n==null?e.defaultValue=""+e._wrapperState.initialValue:e.defaultValue!==""+n&&(e.defaultValue=""+n))}var Aa=Array.isArray;function aa(e,t,n,a){if(e=e.options,t){t={};for(var r=0;r<n.length;r++)t["$"+n[r]]=!0;for(n=0;n<e.length;n++)r=t.hasOwnProperty("$"+e[n].value),e[n].selected!==r&&(e[n].selected=r),r&&a&&(e[n].defaultSelected=!0)}else{for(n=""+Pe(n),t=null,r=0;r<e.length;r++){if(e[r].value===n){e[r].selected=!0,a&&(e[r].defaultSelected=!0);return}t!==null||e[r].disabled||(t=e[r])}t!==null&&(t.selected=!0)}}function Lt(e,t){if(t.dangerouslySetInnerHTML!=null)throw Error(m(91));return R({},t,{value:void 0,defaultValue:void 0,children:""+e._wrapperState.initialValue})}function dn(e,t){var n=t.value;if(n==null){if(n=t.children,t=t.defaultValue,n!=null){if(t!=null)throw Error(m(92));if(Aa(n)){if(1<n.length)throw Error(m(93));n=n[0]}t=n}t==null&&(t=""),n=t}e._wrapperState={initialValue:Pe(n)}}function vn(e,t){var n=Pe(t.value),a=Pe(t.defaultValue);n!=null&&(n=""+n,n!==e.value&&(e.value=n),t.defaultValue==null&&e.defaultValue!==n&&(e.defaultValue=n)),a!=null&&(e.defaultValue=""+a)}function ye(e){var t=e.textContent;t===e._wrapperState.initialValue&&t!==""&&t!==null&&(e.value=t)}function Za(e){switch(e){case"svg":return"http://www.w3.org/2000/svg";case"math":return"http://www.w3.org/1998/Math/MathML";default:return"http://www.w3.org/1999/xhtml"}}function rn(e,t){return e==null||e==="http://www.w3.org/1999/xhtml"?Za(t):e==="http://www.w3.org/2000/svg"&&t==="foreignObject"?"http://www.w3.org/1999/xhtml":e}var Ia,Or=(function(e){return typeof MSApp<"u"&&MSApp.execUnsafeLocalFunction?function(t,n,a,r){MSApp.execUnsafeLocalFunction(function(){return e(t,n,a,r)})}:e})(function(e,t){if(e.namespaceURI!=="http://www.w3.org/2000/svg"||"innerHTML"in e)e.innerHTML=t;else{for(Ia=Ia||document.createElement("div"),Ia.innerHTML="<svg>"+t.valueOf().toString()+"</svg>",t=Ia.firstChild;e.firstChild;)e.removeChild(e.firstChild);for(;t.firstChild;)e.appendChild(t.firstChild)}});function Ye(e,t){if(t){var n=e.firstChild;if(n&&n===e.lastChild&&n.nodeType===3){n.nodeValue=t;return}}e.textContent=t}var Wt={animationIterationCount:!0,aspectRatio:!0,borderImageOutset:!0,borderImageSlice:!0,borderImageWidth:!0,boxFlex:!0,boxFlexGroup:!0,boxOrdinalGroup:!0,columnCount:!0,columns:!0,flex:!0,flexGrow:!0,flexPositive:!0,flexShrink:!0,flexNegative:!0,flexOrder:!0,gridArea:!0,gridRow:!0,gridRowEnd:!0,gridRowSpan:!0,gridRowStart:!0,gridColumn:!0,gridColumnEnd:!0,gridColumnSpan:!0,gridColumnStart:!0,fontWeight:!0,lineClamp:!0,lineHeight:!0,opacity:!0,order:!0,orphans:!0,tabSize:!0,widows:!0,zIndex:!0,zoom:!0,fillOpacity:!0,floodOpacity:!0,stopOpacity:!0,strokeDasharray:!0,strokeDashoffset:!0,strokeMiterlimit:!0,strokeOpacity:!0,strokeWidth:!0},bo=["Webkit","ms","Moz","O"];Object.keys(Wt).forEach(function(e){bo.forEach(function(t){t=t+e.charAt(0).toUpperCase()+e.substring(1),Wt[t]=Wt[e]})});function Br(e,t,n){return t==null||typeof t=="boolean"||t===""?"":n||typeof t!="number"||t===0||Wt.hasOwnProperty(e)&&Wt[e]?(""+t).trim():t+"px"}function ws(e,t){e=e.style;for(var n in t)if(t.hasOwnProperty(n)){var a=n.indexOf("--")===0,r=Br(n,t[n],a);n==="float"&&(n="cssFloat"),a?e.setProperty(n,r):e[n]=r}}var xn=R({menuitem:!0},{area:!0,base:!0,br:!0,col:!0,embed:!0,hr:!0,img:!0,input:!0,keygen:!0,link:!0,meta:!0,param:!0,source:!0,track:!0,wbr:!0});function er(e,t){if(t){if(xn[e]&&(t.children!=null||t.dangerouslySetInnerHTML!=null))throw Error(m(137,e));if(t.dangerouslySetInnerHTML!=null){if(t.children!=null)throw Error(m(60));if(typeof t.dangerouslySetInnerHTML!="object"||!("__html"in t.dangerouslySetInnerHTML))throw Error(m(61))}if(t.style!=null&&typeof t.style!="object")throw Error(m(62))}}function tr(e,t){if(e.indexOf("-")===-1)return typeof t.is=="string";switch(e){case"annotation-xml":case"color-profile":case"font-face":case"font-face-src":case"font-face-uri":case"font-face-format":case"font-face-name":case"missing-glyph":return!1;default:return!0}}var Tt=null;function Fr(e){return e=e.target||e.srcElement||window,e.correspondingUseElement&&(e=e.correspondingUseElement),e.nodeType===3?e.parentNode:e}var jr=null,ra=null,Nn=null;function Rn(e){if(e=es(e)){if(typeof jr!="function")throw Error(m(280));var t=e.stateNode;t&&(t=Rs(t),jr(e.stateNode,e.type,t))}}function Ss(e){ra?Nn?Nn.push(e):Nn=[e]:ra=e}function Ct(){if(ra){var e=ra,t=Nn;if(Nn=ra=null,Rn(e),t)for(e=0;e<t.length;e++)Rn(t[e])}}function Kr(e,t){return e(t)}function yt(){}var nr=!1;function Gr(e,t,n){if(nr)return e(t,n);nr=!0;try{return Kr(e,t,n)}finally{nr=!1,(ra!==null||Nn!==null)&&(yt(),Ct())}}function sa(e,t){var n=e.stateNode;if(n===null)return null;var a=Rs(n);if(a===null)return null;n=a[t];e:switch(t){case"onClick":case"onClickCapture":case"onDoubleClick":case"onDoubleClickCapture":case"onMouseDown":case"onMouseDownCapture":case"onMouseMove":case"onMouseMoveCapture":case"onMouseUp":case"onMouseUpCapture":case"onMouseEnter":(a=!a.disabled)||(e=e.type,a=!(e==="button"||e==="input"||e==="select"||e==="textarea")),e=!a;break e;default:e=!1}if(e)return null;if(n&&typeof n!="function")throw Error(m(231,t,typeof n));return n}var ar=!1;if(ee)try{var oa={};Object.defineProperty(oa,"passive",{get:function(){ar=!0}}),window.addEventListener("test",oa,oa),window.removeEventListener("test",oa,oa)}catch{ar=!1}function La(e,t,n,a,r,s,l,d,u){var w=Array.prototype.slice.call(arguments,3);try{t.apply(n,w)}catch(A){this.onError(A)}}var Ut=!1,Pn=null,xa=!1,Na=null,Ra={onError:function(e){Ut=!0,Pn=e}};function rr(e,t,n,a,r,s,l,d,u){Ut=!1,Pn=null,La.apply(Ra,arguments)}function Pa(e,t,n,a,r,s,l,d,u){if(rr.apply(this,arguments),Ut){if(Ut){var w=Pn;Ut=!1,Pn=null}else throw Error(m(198));xa||(xa=!0,Na=w)}}function pn(e){var t=e,n=e;if(e.alternate)for(;t.return;)t=t.return;else{e=t;do t=e,(t.flags&4098)!==0&&(n=t.return),e=t.return;while(e)}return t.tag===3?n:null}function Ma(e){if(e.tag===13){var t=e.memoizedState;if(t===null&&(e=e.alternate,e!==null&&(t=e.memoizedState)),t!==null)return t.dehydrated}return null}function ks(e){if(pn(e)!==e)throw Error(m(188))}function Hr(e){var t=e.alternate;if(!t){if(t=pn(e),t===null)throw Error(m(188));return t!==e?null:e}for(var n=e,a=t;;){var r=n.return;if(r===null)break;var s=r.alternate;if(s===null){if(a=r.return,a!==null){n=a;continue}break}if(r.child===s.child){for(s=r.child;s;){if(s===n)return ks(r),e;if(s===a)return ks(r),t;s=s.sibling}throw Error(m(188))}if(n.return!==a.return)n=r,a=s;else{for(var l=!1,d=r.child;d;){if(d===n){l=!0,n=r,a=s;break}if(d===a){l=!0,a=r,n=s;break}d=d.sibling}if(!l){for(d=s.child;d;){if(d===n){l=!0,n=s,a=r;break}if(d===a){l=!0,a=s,n=r;break}d=d.sibling}if(!l)throw Error(m(189))}}if(n.alternate!==a)throw Error(m(190))}if(n.tag!==3)throw Error(m(188));return n.stateNode.current===n?e:t}function ia(e){return e=Hr(e),e!==null?o(e):null}function o(e){if(e.tag===5||e.tag===6)return e;for(e=e.child;e!==null;){var t=o(e);if(t!==null)return t;e=e.sibling}return null}var f=y.unstable_scheduleCallback,k=y.unstable_cancelCallback,C=y.unstable_shouldYield,E=y.unstable_requestPaint,p=y.unstable_now,P=y.unstable_getCurrentPriorityLevel,M=y.unstable_ImmediatePriority,W=y.unstable_UserBlockingPriority,K=y.unstable_NormalPriority,$=y.unstable_LowPriority,G=y.unstable_IdlePriority,H=null,pe=null;function Fe(e){if(pe&&typeof pe.onCommitFiberRoot=="function")try{pe.onCommitFiberRoot(H,e,void 0,(e.current.flags&128)===128)}catch{}}var fe=Math.clz32?Math.clz32:De,je=Math.log,_e=Math.LN2;function De(e){return e>>>=0,e===0?32:31-(je(e)/_e|0)|0}var He=64,me=4194304;function Y(e){switch(e&-e){case 1:return 1;case 2:return 2;case 4:return 4;case 8:return 8;case 16:return 16;case 32:return 32;case 64:case 128:case 256:case 512:case 1024:case 2048:case 4096:case 8192:case 16384:case 32768:case 65536:case 131072:case 262144:case 524288:case 1048576:case 2097152:return e&4194240;case 4194304:case 8388608:case 16777216:case 33554432:case 67108864:return e&130023424;case 134217728:return 134217728;case 268435456:return 268435456;case 536870912:return 536870912;case 1073741824:return 1073741824;default:return e}}function re(e,t){var n=e.pendingLanes;if(n===0)return 0;var a=0,r=e.suspendedLanes,s=e.pingedLanes,l=n&268435455;if(l!==0){var d=l&~r;d!==0?a=Y(d):(s&=l,s!==0&&(a=Y(s)))}else l=n&~r,l!==0?a=Y(l):s!==0&&(a=Y(s));if(a===0)return 0;if(t!==0&&t!==a&&(t&r)===0&&(r=a&-a,s=t&-t,r>=s||r===16&&(s&4194240)!==0))return t;if((a&4)!==0&&(a|=n&16),t=e.entangledLanes,t!==0)for(e=e.entanglements,t&=a;0<t;)n=31-fe(t),r=1<<n,a|=e[n],t&=~r;return a}function Ue(e,t){switch(e){case 1:case 2:case 4:return t+250;case 8:case 16:case 32:case 64:case 128:case 256:case 512:case 1024:case 2048:case 4096:case 8192:case 16384:case 32768:case 65536:case 131072:case 262144:case 524288:case 1048576:case 2097152:return t+5e3;case 4194304:case 8388608:case 16777216:case 33554432:case 67108864:return-1;case 134217728:case 268435456:case 536870912:case 1073741824:return-1;default:return-1}}function tt(e,t){for(var n=e.suspendedLanes,a=e.pingedLanes,r=e.expirationTimes,s=e.pendingLanes;0<s;){var l=31-fe(s),d=1<<l,u=r[l];u===-1?((d&n)===0||(d&a)!==0)&&(r[l]=Ue(d,t)):u<=t&&(e.expiredLanes|=d),s&=~d}}function nt(e){return e=e.pendingLanes&-1073741825,e!==0?e:e&1073741824?1073741824:0}function qe(){var e=He;return He<<=1,(He&4194240)===0&&(He=64),e}function Qe(e){for(var t=[],n=0;31>n;n++)t.push(e);return t}function Je(e,t,n){e.pendingLanes|=t,t!==536870912&&(e.suspendedLanes=0,e.pingedLanes=0),e=e.eventTimes,t=31-fe(t),e[t]=n}function at(e,t){var n=e.pendingLanes&~t;e.pendingLanes=t,e.suspendedLanes=0,e.pingedLanes=0,e.expiredLanes&=t,e.mutableReadLanes&=t,e.entangledLanes&=t,t=e.entanglements;var a=e.eventTimes;for(e=e.expirationTimes;0<n;){var r=31-fe(n),s=1<<r;t[r]=0,a[r]=-1,e[r]=-1,n&=~s}}function lt(e,t){var n=e.entangledLanes|=t;for(e=e.entanglements;n;){var a=31-fe(n),r=1<<a;r&t|e[a]&t&&(e[a]|=t),n&=~r}}var be=0;function Ve(e){return e&=-e,1<e?4<e?(e&268435455)!==0?16:536870912:4:1}var wt,Mt,sn,Dt,ft,mt=!1,$e=[],Ot=null,Et=null,Ze=null,bn=new Map,xt=new Map,vt=[],Xt="mousedown mouseup touchcancel touchend touchstart auxclick dblclick pointercancel pointerdown pointerup dragend dragstart drop compositionend compositionstart keydown keypress keyup input textInput copy cut paste click change contextmenu reset submit".split(" ");function qt(e,t){switch(e){case"focusin":case"focusout":Ot=null;break;case"dragenter":case"dragleave":Et=null;break;case"mouseover":case"mouseout":Ze=null;break;case"pointerover":case"pointerout":bn.delete(t.pointerId);break;case"gotpointercapture":case"lostpointercapture":xt.delete(t.pointerId)}}function Bt(e,t,n,a,r,s){return e===null||e.nativeEvent!==s?(e={blockedOn:t,domEventName:n,eventSystemFlags:a,nativeEvent:s,targetContainers:[r]},t!==null&&(t=es(t),t!==null&&Mt(t)),e):(e.eventSystemFlags|=a,t=e.targetContainers,r!==null&&t.indexOf(r)===-1&&t.push(r),e)}function wn(e,t,n,a,r){switch(t){case"focusin":return Ot=Bt(Ot,e,t,n,a,r),!0;case"dragenter":return Et=Bt(Et,e,t,n,a,r),!0;case"mouseover":return Ze=Bt(Ze,e,t,n,a,r),!0;case"pointerover":var s=r.pointerId;return bn.set(s,Bt(bn.get(s)||null,e,t,n,a,r)),!0;case"gotpointercapture":return s=r.pointerId,xt.set(s,Bt(xt.get(s)||null,e,t,n,a,r)),!0}return!1}function Qt(e){var t=ja(e.target);if(t!==null){var n=pn(t);if(n!==null){if(t=n.tag,t===13){if(t=Ma(n),t!==null){e.blockedOn=t,ft(e.priority,function(){sn(n)});return}}else if(t===3&&n.stateNode.current.memoizedState.isDehydrated){e.blockedOn=n.tag===3?n.stateNode.containerInfo:null;return}}}e.blockedOn=null}function zt(e){if(e.blockedOn!==null)return!1;for(var t=e.targetContainers;0<t.length;){var n=la(e.domEventName,e.eventSystemFlags,t[0],e.nativeEvent);if(n===null){n=e.nativeEvent;var a=new n.constructor(n.type,n);Tt=a,n.target.dispatchEvent(a),Tt=null}else return t=es(n),t!==null&&Mt(t),e.blockedOn=n,!1;t.shift()}return!0}function Wn(e,t,n){zt(e)&&n.delete(t)}function et(){mt=!1,Ot!==null&&zt(Ot)&&(Ot=null),Et!==null&&zt(Et)&&(Et=null),Ze!==null&&zt(Ze)&&(Ze=null),bn.forEach(Wn),xt.forEach(Wn)}function Yt(e,t){e.blockedOn===t&&(e.blockedOn=null,mt||(mt=!0,y.unstable_scheduleCallback(y.unstable_NormalPriority,et)))}function Sn(e){function t(r){return Yt(r,e)}if(0<$e.length){Yt($e[0],e);for(var n=1;n<$e.length;n++){var a=$e[n];a.blockedOn===e&&(a.blockedOn=null)}}for(Ot!==null&&Yt(Ot,e),Et!==null&&Yt(Et,e),Ze!==null&&Yt(Ze,e),bn.forEach(t),xt.forEach(t),n=0;n<vt.length;n++)a=vt[n],a.blockedOn===e&&(a.blockedOn=null);for(;0<vt.length&&(n=vt[0],n.blockedOn===null);)Qt(n),n.blockedOn===null&&vt.shift()}var Un=F.ReactCurrentBatchConfig,qn=!0;function sr(e,t,n,a){var r=be,s=Un.transition;Un.transition=null;try{be=1,Da(e,t,n,a)}finally{be=r,Un.transition=s}}function or(e,t,n,a){var r=be,s=Un.transition;Un.transition=null;try{be=4,Da(e,t,n,a)}finally{be=r,Un.transition=s}}function Da(e,t,n,a){if(qn){var r=la(e,t,n,a);if(r===null)Ro(e,t,a,Le,n),qt(e,a);else if(wn(r,e,t,n,a))a.stopPropagation();else if(qt(e,a),t&4&&-1<Xt.indexOf(e)){for(;r!==null;){var s=es(r);if(s!==null&&wt(s),s=la(e,t,n,a),s===null&&Ro(e,t,a,Le,n),s===r)break;r=s}r!==null&&a.stopPropagation()}else Ro(e,t,a,null,n)}}var Le=null;function la(e,t,n,a){if(Le=null,e=Fr(a),e=ja(e),e!==null)if(t=pn(e),t===null)e=null;else if(n=t.tag,n===13){if(e=Ma(t),e!==null)return e;e=null}else if(n===3){if(t.stateNode.current.memoizedState.isDehydrated)return t.tag===3?t.stateNode.containerInfo:null;e=null}else t!==e&&(e=null);return Le=e,null}function Ts(e){switch(e){case"cancel":case"click":case"close":case"contextmenu":case"copy":case"cut":case"auxclick":case"dblclick":case"dragend":case"dragstart":case"drop":case"focusin":case"focusout":case"input":case"invalid":case"keydown":case"keypress":case"keyup":case"mousedown":case"mouseup":case"paste":case"pause":case"play":case"pointercancel":case"pointerdown":case"pointerup":case"ratechange":case"reset":case"resize":case"seeked":case"submit":case"touchcancel":case"touchend":case"touchstart":case"volumechange":case"change":case"selectionchange":case"textInput":case"compositionstart":case"compositionend":case"compositionupdate":case"beforeblur":case"afterblur":case"beforeinput":case"blur":case"fullscreenchange":case"focus":case"hashchange":case"popstate":case"select":case"selectstart":return 1;case"drag":case"dragenter":case"dragexit":case"dragleave":case"dragover":case"mousemove":case"mouseout":case"mouseover":case"pointermove":case"pointerout":case"pointerover":case"scroll":case"toggle":case"touchmove":case"wheel":case"mouseenter":case"mouseleave":case"pointerenter":case"pointerleave":return 4;case"message":switch(P()){case M:return 1;case W:return 4;case K:case $:return 16;case G:return 536870912;default:return 16}default:return 16}}var kn=null,ir=null,Oa=null;function Ba(){if(Oa)return Oa;var e,t=ir,n=t.length,a,r="value"in kn?kn.value:kn.textContent,s=r.length;for(e=0;e<n&&t[e]===r[e];e++);var l=n-e;for(a=1;a<=l&&t[n-a]===r[s-a];a++);return Oa=r.slice(e,1<a?1-a:void 0)}function Fa(e){var t=e.keyCode;return"charCode"in e?(e=e.charCode,e===0&&t===13&&(e=13)):e=t,e===10&&(e=13),32<=e||e===13?e:0}function ca(){return!0}function lr(){return!1}function Ft(e){function t(n,a,r,s,l){this._reactName=n,this._targetInst=r,this.type=a,this.nativeEvent=s,this.target=l,this.currentTarget=null;for(var d in e)e.hasOwnProperty(d)&&(n=e[d],this[d]=n?n(s):s[d]);return this.isDefaultPrevented=(s.defaultPrevented!=null?s.defaultPrevented:s.returnValue===!1)?ca:lr,this.isPropagationStopped=lr,this}return R(t.prototype,{preventDefault:function(){this.defaultPrevented=!0;var n=this.nativeEvent;n&&(n.preventDefault?n.preventDefault():typeof n.returnValue!="unknown"&&(n.returnValue=!1),this.isDefaultPrevented=ca)},stopPropagation:function(){var n=this.nativeEvent;n&&(n.stopPropagation?n.stopPropagation():typeof n.cancelBubble!="unknown"&&(n.cancelBubble=!0),this.isPropagationStopped=ca)},persist:function(){},isPersistent:ca}),t}var Qn={eventPhase:0,bubbles:0,cancelable:0,timeStamp:function(e){return e.timeStamp||Date.now()},defaultPrevented:0,isTrusted:0},cr=Ft(Qn),zn=R({},Qn,{view:0,detail:0}),Tn=Ft(zn),Mn,Dn,On,Yn=R({},zn,{screenX:0,screenY:0,clientX:0,clientY:0,pageX:0,pageY:0,ctrlKey:0,shiftKey:0,altKey:0,metaKey:0,getModifierState:So,button:0,buttons:0,relatedTarget:function(e){return e.relatedTarget===void 0?e.fromElement===e.srcElement?e.toElement:e.fromElement:e.relatedTarget},movementX:function(e){return"movementX"in e?e.movementX:(e!==On&&(On&&e.type==="mousemove"?(Mn=e.screenX-On.screenX,Dn=e.screenY-On.screenY):Dn=Mn=0,On=e),Mn)},movementY:function(e){return"movementY"in e?e.movementY:Dn}}),da=Ft(Yn),Cs=R({},Yn,{dataTransfer:0}),Wr=Ft(Cs),dr=R({},zn,{relatedTarget:0}),Ur=Ft(dr),wo=R({},Qn,{animationName:0,elapsedTime:0,pseudoElement:0}),Rd=Ft(wo),Pd=R({},Qn,{clipboardData:function(e){return"clipboardData"in e?e.clipboardData:window.clipboardData}}),Md=Ft(Pd),Dd=R({},Qn,{data:0}),Zi=Ft(Dd),Od={Esc:"Escape",Spacebar:" ",Left:"ArrowLeft",Up:"ArrowUp",Right:"ArrowRight",Down:"ArrowDown",Del:"Delete",Win:"OS",Menu:"ContextMenu",Apps:"ContextMenu",Scroll:"ScrollLock",MozPrintableKey:"Unidentified"},Bd={8:"Backspace",9:"Tab",12:"Clear",13:"Enter",16:"Shift",17:"Control",18:"Alt",19:"Pause",20:"CapsLock",27:"Escape",32:" ",33:"PageUp",34:"PageDown",35:"End",36:"Home",37:"ArrowLeft",38:"ArrowUp",39:"ArrowRight",40:"ArrowDown",45:"Insert",46:"Delete",112:"F1",113:"F2",114:"F3",115:"F4",116:"F5",117:"F6",118:"F7",119:"F8",120:"F9",121:"F10",122:"F11",123:"F12",144:"NumLock",145:"ScrollLock",224:"Meta"},Fd={Alt:"altKey",Control:"ctrlKey",Meta:"metaKey",Shift:"shiftKey"};function jd(e){var t=this.nativeEvent;return t.getModifierState?t.getModifierState(e):(e=Fd[e])?!!t[e]:!1}function So(){return jd}var Kd=R({},zn,{key:function(e){if(e.key){var t=Od[e.key]||e.key;if(t!=="Unidentified")return t}return e.type==="keypress"?(e=Fa(e),e===13?"Enter":String.fromCharCode(e)):e.type==="keydown"||e.type==="keyup"?Bd[e.keyCode]||"Unidentified":""},code:0,location:0,ctrlKey:0,shiftKey:0,altKey:0,metaKey:0,repeat:0,locale:0,getModifierState:So,charCode:function(e){return e.type==="keypress"?Fa(e):0},keyCode:function(e){return e.type==="keydown"||e.type==="keyup"?e.keyCode:0},which:function(e){return e.type==="keypress"?Fa(e):e.type==="keydown"||e.type==="keyup"?e.keyCode:0}}),Gd=Ft(Kd),Hd=R({},Yn,{pointerId:0,width:0,height:0,pressure:0,tangentialPressure:0,tiltX:0,tiltY:0,twist:0,pointerType:0,isPrimary:0}),el=Ft(Hd),Wd=R({},zn,{touches:0,targetTouches:0,changedTouches:0,altKey:0,metaKey:0,ctrlKey:0,shiftKey:0,getModifierState:So}),Ud=Ft(Wd),qd=R({},Qn,{propertyName:0,elapsedTime:0,pseudoElement:0}),Qd=Ft(qd),zd=R({},Yn,{deltaX:function(e){return"deltaX"in e?e.deltaX:"wheelDeltaX"in e?-e.wheelDeltaX:0},deltaY:function(e){return"deltaY"in e?e.deltaY:"wheelDeltaY"in e?-e.wheelDeltaY:"wheelDelta"in e?-e.wheelDelta:0},deltaZ:0,deltaMode:0}),Yd=Ft(zd),Vd=[9,13,27,32],ko=ee&&"CompositionEvent"in window,qr=null;ee&&"documentMode"in document&&(qr=document.documentMode);var $d=ee&&"TextEvent"in window&&!qr,tl=ee&&(!ko||qr&&8<qr&&11>=qr),nl=" ",al=!1;function rl(e,t){switch(e){case"keyup":return Vd.indexOf(t.keyCode)!==-1;case"keydown":return t.keyCode!==229;case"keypress":case"mousedown":case"focusout":return!0;default:return!1}}function sl(e){return e=e.detail,typeof e=="object"&&"data"in e?e.data:null}var pr=!1;function Xd(e,t){switch(e){case"compositionend":return sl(t);case"keypress":return t.which!==32?null:(al=!0,nl);case"textInput":return e=t.data,e===nl&&al?null:e;default:return null}}function Jd(e,t){if(pr)return e==="compositionend"||!ko&&rl(e,t)?(e=Ba(),Oa=ir=kn=null,pr=!1,e):null;switch(e){case"paste":return null;case"keypress":if(!(t.ctrlKey||t.altKey||t.metaKey)||t.ctrlKey&&t.altKey){if(t.char&&1<t.char.length)return t.char;if(t.which)return String.fromCharCode(t.which)}return null;case"compositionend":return tl&&t.locale!=="ko"?null:t.data;default:return null}}var Zd={color:!0,date:!0,datetime:!0,"datetime-local":!0,email:!0,month:!0,number:!0,password:!0,range:!0,search:!0,tel:!0,text:!0,time:!0,url:!0,week:!0};function ol(e){var t=e&&e.nodeName&&e.nodeName.toLowerCase();return t==="input"?!!Zd[e.type]:t==="textarea"}function il(e,t,n,a){Ss(a),t=Ls(t,"onChange"),0<t.length&&(n=new cr("onChange","change",null,n,a),e.push({event:n,listeners:t}))}var Qr=null,zr=null;function ep(e){El(e,0)}function Es(e){var t=yr(e);if(Pr(t))return e}function tp(e,t){if(e==="change")return t}var ll=!1;if(ee){var To;if(ee){var Co="oninput"in document;if(!Co){var cl=document.createElement("div");cl.setAttribute("oninput","return;"),Co=typeof cl.oninput=="function"}To=Co}else To=!1;ll=To&&(!document.documentMode||9<document.documentMode)}function dl(){Qr&&(Qr.detachEvent("onpropertychange",pl),zr=Qr=null)}function pl(e){if(e.propertyName==="value"&&Es(zr)){var t=[];il(t,zr,e,Fr(e)),Gr(ep,t)}}function np(e,t,n){e==="focusin"?(dl(),Qr=t,zr=n,Qr.attachEvent("onpropertychange",pl)):e==="focusout"&&dl()}function ap(e){if(e==="selectionchange"||e==="keyup"||e==="keydown")return Es(zr)}function rp(e,t){if(e==="click")return Es(t)}function sp(e,t){if(e==="input"||e==="change")return Es(t)}function op(e,t){return e===t&&(e!==0||1/e===1/t)||e!==e&&t!==t}var Cn=typeof Object.is=="function"?Object.is:op;function Yr(e,t){if(Cn(e,t))return!0;if(typeof e!="object"||e===null||typeof t!="object"||t===null)return!1;var n=Object.keys(e),a=Object.keys(t);if(n.length!==a.length)return!1;for(a=0;a<n.length;a++){var r=n[a];if(!z.call(t,r)||!Cn(e[r],t[r]))return!1}return!0}function ul(e){for(;e&&e.firstChild;)e=e.firstChild;return e}function ml(e,t){var n=ul(e);e=0;for(var a;n;){if(n.nodeType===3){if(a=e+n.textContent.length,e<=t&&a>=t)return{node:n,offset:t-e};e=a}e:{for(;n;){if(n.nextSibling){n=n.nextSibling;break e}n=n.parentNode}n=void 0}n=ul(n)}}function hl(e,t){return e&&t?e===t?!0:e&&e.nodeType===3?!1:t&&t.nodeType===3?hl(e,t.parentNode):"contains"in e?e.contains(t):e.compareDocumentPosition?!!(e.compareDocumentPosition(t)&16):!1:!1}function gl(){for(var e=window,t=Hn();t instanceof e.HTMLIFrameElement;){try{var n=typeof t.contentWindow.location.href=="string"}catch{n=!1}if(n)e=t.contentWindow;else break;t=Hn(e.document)}return t}function Eo(e){var t=e&&e.nodeName&&e.nodeName.toLowerCase();return t&&(t==="input"&&(e.type==="text"||e.type==="search"||e.type==="tel"||e.type==="url"||e.type==="password")||t==="textarea"||e.contentEditable==="true")}function ip(e){var t=gl(),n=e.focusedElem,a=e.selectionRange;if(t!==n&&n&&n.ownerDocument&&hl(n.ownerDocument.documentElement,n)){if(a!==null&&Eo(n)){if(t=a.start,e=a.end,e===void 0&&(e=t),"selectionStart"in n)n.selectionStart=t,n.selectionEnd=Math.min(e,n.value.length);else if(e=(t=n.ownerDocument||document)&&t.defaultView||window,e.getSelection){e=e.getSelection();var r=n.textContent.length,s=Math.min(a.start,r);a=a.end===void 0?s:Math.min(a.end,r),!e.extend&&s>a&&(r=a,a=s,s=r),r=ml(n,s);var l=ml(n,a);r&&l&&(e.rangeCount!==1||e.anchorNode!==r.node||e.anchorOffset!==r.offset||e.focusNode!==l.node||e.focusOffset!==l.offset)&&(t=t.createRange(),t.setStart(r.node,r.offset),e.removeAllRanges(),s>a?(e.addRange(t),e.extend(l.node,l.offset)):(t.setEnd(l.node,l.offset),e.addRange(t)))}}for(t=[],e=n;e=e.parentNode;)e.nodeType===1&&t.push({element:e,left:e.scrollLeft,top:e.scrollTop});for(typeof n.focus=="function"&&n.focus(),n=0;n<t.length;n++)e=t[n],e.element.scrollLeft=e.left,e.element.scrollTop=e.top}}var lp=ee&&"documentMode"in document&&11>=document.documentMode,ur=null,_o=null,Vr=null,Ao=!1;function yl(e,t,n){var a=n.window===n?n.document:n.nodeType===9?n:n.ownerDocument;Ao||ur==null||ur!==Hn(a)||(a=ur,"selectionStart"in a&&Eo(a)?a={start:a.selectionStart,end:a.selectionEnd}:(a=(a.ownerDocument&&a.ownerDocument.defaultView||window).getSelection(),a={anchorNode:a.anchorNode,anchorOffset:a.anchorOffset,focusNode:a.focusNode,focusOffset:a.focusOffset}),Vr&&Yr(Vr,a)||(Vr=a,a=Ls(_o,"onSelect"),0<a.length&&(t=new cr("onSelect","select",null,t,n),e.push({event:t,listeners:a}),t.target=ur)))}function _s(e,t){var n={};return n[e.toLowerCase()]=t.toLowerCase(),n["Webkit"+e]="webkit"+t,n["Moz"+e]="moz"+t,n}var mr={animationend:_s("Animation","AnimationEnd"),animationiteration:_s("Animation","AnimationIteration"),animationstart:_s("Animation","AnimationStart"),transitionend:_s("Transition","TransitionEnd")},Io={},fl={};ee&&(fl=document.createElement("div").style,"AnimationEvent"in window||(delete mr.animationend.animation,delete mr.animationiteration.animation,delete mr.animationstart.animation),"TransitionEvent"in window||delete mr.transitionend.transition);function As(e){if(Io[e])return Io[e];if(!mr[e])return e;var t=mr[e],n;for(n in t)if(t.hasOwnProperty(n)&&n in fl)return Io[e]=t[n];return e}var vl=As("animationend"),bl=As("animationiteration"),wl=As("animationstart"),Sl=As("transitionend"),kl=new Map,Tl="abort auxClick cancel canPlay canPlayThrough click close contextMenu copy cut drag dragEnd dragEnter dragExit dragLeave dragOver dragStart drop durationChange emptied encrypted ended error gotPointerCapture input invalid keyDown keyPress keyUp load loadedData loadedMetadata loadStart lostPointerCapture mouseDown mouseMove mouseOut mouseOver mouseUp paste pause play playing pointerCancel pointerDown pointerMove pointerOut pointerOver pointerUp progress rateChange reset resize seeked seeking stalled submit suspend timeUpdate touchCancel touchEnd touchStart volumeChange scroll toggle touchMove waiting wheel".split(" ");function pa(e,t){kl.set(e,t),I(t,[e])}for(var Lo=0;Lo<Tl.length;Lo++){var xo=Tl[Lo],cp=xo.toLowerCase(),dp=xo[0].toUpperCase()+xo.slice(1);pa(cp,"on"+dp)}pa(vl,"onAnimationEnd"),pa(bl,"onAnimationIteration"),pa(wl,"onAnimationStart"),pa("dblclick","onDoubleClick"),pa("focusin","onFocus"),pa("focusout","onBlur"),pa(Sl,"onTransitionEnd"),O("onMouseEnter",["mouseout","mouseover"]),O("onMouseLeave",["mouseout","mouseover"]),O("onPointerEnter",["pointerout","pointerover"]),O("onPointerLeave",["pointerout","pointerover"]),I("onChange","change click focusin focusout input keydown keyup selectionchange".split(" ")),I("onSelect","focusout contextmenu dragend focusin keydown keyup mousedown mouseup selectionchange".split(" ")),I("onBeforeInput",["compositionend","keypress","textInput","paste"]),I("onCompositionEnd","compositionend focusout keydown keypress keyup mousedown".split(" ")),I("onCompositionStart","compositionstart focusout keydown keypress keyup mousedown".split(" ")),I("onCompositionUpdate","compositionupdate focusout keydown keypress keyup mousedown".split(" "));var $r="abort canplay canplaythrough durationchange emptied encrypted ended error loadeddata loadedmetadata loadstart pause play playing progress ratechange resize seeked seeking stalled suspend timeupdate volumechange waiting".split(" "),pp=new Set("cancel close invalid load scroll toggle".split(" ").concat($r));function Cl(e,t,n){var a=e.type||"unknown-event";e.currentTarget=n,Pa(a,t,void 0,e),e.currentTarget=null}function El(e,t){t=(t&4)!==0;for(var n=0;n<e.length;n++){var a=e[n],r=a.event;a=a.listeners;e:{var s=void 0;if(t)for(var l=a.length-1;0<=l;l--){var d=a[l],u=d.instance,w=d.currentTarget;if(d=d.listener,u!==s&&r.isPropagationStopped())break e;Cl(r,d,w),s=u}else for(l=0;l<a.length;l++){if(d=a[l],u=d.instance,w=d.currentTarget,d=d.listener,u!==s&&r.isPropagationStopped())break e;Cl(r,d,w),s=u}}}if(xa)throw e=Na,xa=!1,Na=null,e}function ot(e,t){var n=t[Fo];n===void 0&&(n=t[Fo]=new Set);var a=e+"__bubble";n.has(a)||(_l(t,e,2,!1),n.add(a))}function No(e,t,n){var a=0;t&&(a|=4),_l(n,e,a,t)}var Is="_reactListening"+Math.random().toString(36).slice(2);function Xr(e){if(!e[Is]){e[Is]=!0,L.forEach(function(n){n!=="selectionchange"&&(pp.has(n)||No(n,!1,e),No(n,!0,e))});var t=e.nodeType===9?e:e.ownerDocument;t===null||t[Is]||(t[Is]=!0,No("selectionchange",!1,t))}}function _l(e,t,n,a){switch(Ts(t)){case 1:var r=sr;break;case 4:r=or;break;default:r=Da}n=r.bind(null,t,n,e),r=void 0,!ar||t!=="touchstart"&&t!=="touchmove"&&t!=="wheel"||(r=!0),a?r!==void 0?e.addEventListener(t,n,{capture:!0,passive:r}):e.addEventListener(t,n,!0):r!==void 0?e.addEventListener(t,n,{passive:r}):e.addEventListener(t,n,!1)}function Ro(e,t,n,a,r){var s=a;if((t&1)===0&&(t&2)===0&&a!==null)e:for(;;){if(a===null)return;var l=a.tag;if(l===3||l===4){var d=a.stateNode.containerInfo;if(d===r||d.nodeType===8&&d.parentNode===r)break;if(l===4)for(l=a.return;l!==null;){var u=l.tag;if((u===3||u===4)&&(u=l.stateNode.containerInfo,u===r||u.nodeType===8&&u.parentNode===r))return;l=l.return}for(;d!==null;){if(l=ja(d),l===null)return;if(u=l.tag,u===5||u===6){a=s=l;continue e}d=d.parentNode}}a=a.return}Gr(function(){var w=s,A=Fr(n),N=[];e:{var _=kl.get(e);if(_!==void 0){var U=cr,X=e;switch(e){case"keypress":if(Fa(n)===0)break e;case"keydown":case"keyup":U=Gd;break;case"focusin":X="focus",U=Ur;break;case"focusout":X="blur",U=Ur;break;case"beforeblur":case"afterblur":U=Ur;break;case"click":if(n.button===2)break e;case"auxclick":case"dblclick":case"mousedown":case"mousemove":case"mouseup":case"mouseout":case"mouseover":case"contextmenu":U=da;break;case"drag":case"dragend":case"dragenter":case"dragexit":case"dragleave":case"dragover":case"dragstart":case"drop":U=Wr;break;case"touchcancel":case"touchend":case"touchmove":case"touchstart":U=Ud;break;case vl:case bl:case wl:U=Rd;break;case Sl:U=Qd;break;case"scroll":U=Tn;break;case"wheel":U=Yd;break;case"copy":case"cut":case"paste":U=Md;break;case"gotpointercapture":case"lostpointercapture":case"pointercancel":case"pointerdown":case"pointermove":case"pointerout":case"pointerover":case"pointerup":U=el}var J=(t&4)!==0,ht=!J&&e==="scroll",v=J?_!==null?_+"Capture":null:_;J=[];for(var g=w,b;g!==null;){b=g;var D=b.stateNode;if(b.tag===5&&D!==null&&(b=D,v!==null&&(D=sa(g,v),D!=null&&J.push(Jr(g,D,b)))),ht)break;g=g.return}0<J.length&&(_=new U(_,X,null,n,A),N.push({event:_,listeners:J}))}}if((t&7)===0){e:{if(_=e==="mouseover"||e==="pointerover",U=e==="mouseout"||e==="pointerout",_&&n!==Tt&&(X=n.relatedTarget||n.fromElement)&&(ja(X)||X[Vn]))break e;if((U||_)&&(_=A.window===A?A:(_=A.ownerDocument)?_.defaultView||_.parentWindow:window,U?(X=n.relatedTarget||n.toElement,U=w,X=X?ja(X):null,X!==null&&(ht=pn(X),X!==ht||X.tag!==5&&X.tag!==6)&&(X=null)):(U=null,X=w),U!==X)){if(J=da,D="onMouseLeave",v="onMouseEnter",g="mouse",(e==="pointerout"||e==="pointerover")&&(J=el,D="onPointerLeave",v="onPointerEnter",g="pointer"),ht=U==null?_:yr(U),b=X==null?_:yr(X),_=new J(D,g+"leave",U,n,A),_.target=ht,_.relatedTarget=b,D=null,ja(A)===w&&(J=new J(v,g+"enter",X,n,A),J.target=b,J.relatedTarget=ht,D=J),ht=D,U&&X)t:{for(J=U,v=X,g=0,b=J;b;b=hr(b))g++;for(b=0,D=v;D;D=hr(D))b++;for(;0<g-b;)J=hr(J),g--;for(;0<b-g;)v=hr(v),b--;for(;g--;){if(J===v||v!==null&&J===v.alternate)break t;J=hr(J),v=hr(v)}J=null}else J=null;U!==null&&Al(N,_,U,J,!1),X!==null&&ht!==null&&Al(N,ht,X,J,!0)}}e:{if(_=w?yr(w):window,U=_.nodeName&&_.nodeName.toLowerCase(),U==="select"||U==="input"&&_.type==="file")var ne=tp;else if(ol(_))if(ll)ne=sp;else{ne=ap;var he=np}else(U=_.nodeName)&&U.toLowerCase()==="input"&&(_.type==="checkbox"||_.type==="radio")&&(ne=rp);if(ne&&(ne=ne(e,w))){il(N,ne,n,A);break e}he&&he(e,_,w),e==="focusout"&&(he=_._wrapperState)&&he.controlled&&_.type==="number"&&Dr(_,"number",_.value)}switch(he=w?yr(w):window,e){case"focusin":(ol(he)||he.contentEditable==="true")&&(ur=he,_o=w,Vr=null);break;case"focusout":Vr=_o=ur=null;break;case"mousedown":Ao=!0;break;case"contextmenu":case"mouseup":case"dragend":Ao=!1,yl(N,n,A);break;case"selectionchange":if(lp)break;case"keydown":case"keyup":yl(N,n,A)}var ge;if(ko)e:{switch(e){case"compositionstart":var we="onCompositionStart";break e;case"compositionend":we="onCompositionEnd";break e;case"compositionupdate":we="onCompositionUpdate";break e}we=void 0}else pr?rl(e,n)&&(we="onCompositionEnd"):e==="keydown"&&n.keyCode===229&&(we="onCompositionStart");we&&(tl&&n.locale!=="ko"&&(pr||we!=="onCompositionStart"?we==="onCompositionEnd"&&pr&&(ge=Ba()):(kn=A,ir="value"in kn?kn.value:kn.textContent,pr=!0)),he=Ls(w,we),0<he.length&&(we=new Zi(we,e,null,n,A),N.push({event:we,listeners:he}),ge?we.data=ge:(ge=sl(n),ge!==null&&(we.data=ge)))),(ge=$d?Xd(e,n):Jd(e,n))&&(w=Ls(w,"onBeforeInput"),0<w.length&&(A=new Zi("onBeforeInput","beforeinput",null,n,A),N.push({event:A,listeners:w}),A.data=ge))}El(N,t)})}function Jr(e,t,n){return{instance:e,listener:t,currentTarget:n}}function Ls(e,t){for(var n=t+"Capture",a=[];e!==null;){var r=e,s=r.stateNode;r.tag===5&&s!==null&&(r=s,s=sa(e,n),s!=null&&a.unshift(Jr(e,s,r)),s=sa(e,t),s!=null&&a.push(Jr(e,s,r))),e=e.return}return a}function hr(e){if(e===null)return null;do e=e.return;while(e&&e.tag!==5);return e||null}function Al(e,t,n,a,r){for(var s=t._reactName,l=[];n!==null&&n!==a;){var d=n,u=d.alternate,w=d.stateNode;if(u!==null&&u===a)break;d.tag===5&&w!==null&&(d=w,r?(u=sa(n,s),u!=null&&l.unshift(Jr(n,u,d))):r||(u=sa(n,s),u!=null&&l.push(Jr(n,u,d)))),n=n.return}l.length!==0&&e.push({event:t,listeners:l})}var up=/\r\n?/g,mp=/\u0000|\uFFFD/g;function Il(e){return(typeof e=="string"?e:""+e).replace(up,`
`).replace(mp,"")}function xs(e,t,n){if(t=Il(t),Il(e)!==t&&n)throw Error(m(425))}function Ns(){}var Po=null,Mo=null;function Do(e,t){return e==="textarea"||e==="noscript"||typeof t.children=="string"||typeof t.children=="number"||typeof t.dangerouslySetInnerHTML=="object"&&t.dangerouslySetInnerHTML!==null&&t.dangerouslySetInnerHTML.__html!=null}var Oo=typeof setTimeout=="function"?setTimeout:void 0,hp=typeof clearTimeout=="function"?clearTimeout:void 0,Ll=typeof Promise=="function"?Promise:void 0,gp=typeof queueMicrotask=="function"?queueMicrotask:typeof Ll<"u"?function(e){return Ll.resolve(null).then(e).catch(yp)}:Oo;function yp(e){setTimeout(function(){throw e})}function Bo(e,t){var n=t,a=0;do{var r=n.nextSibling;if(e.removeChild(n),r&&r.nodeType===8)if(n=r.data,n==="/$"){if(a===0){e.removeChild(r),Sn(t);return}a--}else n!=="$"&&n!=="$?"&&n!=="$!"||a++;n=r}while(n);Sn(t)}function ua(e){for(;e!=null;e=e.nextSibling){var t=e.nodeType;if(t===1||t===3)break;if(t===8){if(t=e.data,t==="$"||t==="$!"||t==="$?")break;if(t==="/$")return null}}return e}function xl(e){e=e.previousSibling;for(var t=0;e;){if(e.nodeType===8){var n=e.data;if(n==="$"||n==="$!"||n==="$?"){if(t===0)return e;t--}else n==="/$"&&t++}e=e.previousSibling}return null}var gr=Math.random().toString(36).slice(2),Bn="__reactFiber$"+gr,Zr="__reactProps$"+gr,Vn="__reactContainer$"+gr,Fo="__reactEvents$"+gr,fp="__reactListeners$"+gr,vp="__reactHandles$"+gr;function ja(e){var t=e[Bn];if(t)return t;for(var n=e.parentNode;n;){if(t=n[Vn]||n[Bn]){if(n=t.alternate,t.child!==null||n!==null&&n.child!==null)for(e=xl(e);e!==null;){if(n=e[Bn])return n;e=xl(e)}return t}e=n,n=e.parentNode}return null}function es(e){return e=e[Bn]||e[Vn],!e||e.tag!==5&&e.tag!==6&&e.tag!==13&&e.tag!==3?null:e}function yr(e){if(e.tag===5||e.tag===6)return e.stateNode;throw Error(m(33))}function Rs(e){return e[Zr]||null}var jo=[],fr=-1;function ma(e){return{current:e}}function it(e){0>fr||(e.current=jo[fr],jo[fr]=null,fr--)}function rt(e,t){fr++,jo[fr]=e.current,e.current=t}var ha={},jt=ma(ha),Jt=ma(!1),Ka=ha;function vr(e,t){var n=e.type.contextTypes;if(!n)return ha;var a=e.stateNode;if(a&&a.__reactInternalMemoizedUnmaskedChildContext===t)return a.__reactInternalMemoizedMaskedChildContext;var r={},s;for(s in n)r[s]=t[s];return a&&(e=e.stateNode,e.__reactInternalMemoizedUnmaskedChildContext=t,e.__reactInternalMemoizedMaskedChildContext=r),r}function Zt(e){return e=e.childContextTypes,e!=null}function Ps(){it(Jt),it(jt)}function Nl(e,t,n){if(jt.current!==ha)throw Error(m(168));rt(jt,t),rt(Jt,n)}function Rl(e,t,n){var a=e.stateNode;if(t=t.childContextTypes,typeof a.getChildContext!="function")return n;a=a.getChildContext();for(var r in a)if(!(r in t))throw Error(m(108,Ce(e)||"Unknown",r));return R({},n,a)}function Ms(e){return e=(e=e.stateNode)&&e.__reactInternalMemoizedMergedChildContext||ha,Ka=jt.current,rt(jt,e),rt(Jt,Jt.current),!0}function Pl(e,t,n){var a=e.stateNode;if(!a)throw Error(m(169));n?(e=Rl(e,t,Ka),a.__reactInternalMemoizedMergedChildContext=e,it(Jt),it(jt),rt(jt,e)):it(Jt),rt(Jt,n)}var $n=null,Ds=!1,Ko=!1;function Ml(e){$n===null?$n=[e]:$n.push(e)}function bp(e){Ds=!0,Ml(e)}function ga(){if(!Ko&&$n!==null){Ko=!0;var e=0,t=be;try{var n=$n;for(be=1;e<n.length;e++){var a=n[e];do a=a(!0);while(a!==null)}$n=null,Ds=!1}catch(r){throw $n!==null&&($n=$n.slice(e+1)),f(M,ga),r}finally{be=t,Ko=!1}}return null}var br=[],wr=0,Os=null,Bs=0,un=[],mn=0,Ga=null,Xn=1,Jn="";function Ha(e,t){br[wr++]=Bs,br[wr++]=Os,Os=e,Bs=t}function Dl(e,t,n){un[mn++]=Xn,un[mn++]=Jn,un[mn++]=Ga,Ga=e;var a=Xn;e=Jn;var r=32-fe(a)-1;a&=~(1<<r),n+=1;var s=32-fe(t)+r;if(30<s){var l=r-r%5;s=(a&(1<<l)-1).toString(32),a>>=l,r-=l,Xn=1<<32-fe(t)+r|n<<r|a,Jn=s+e}else Xn=1<<s|n<<r|a,Jn=e}function Go(e){e.return!==null&&(Ha(e,1),Dl(e,1,0))}function Ho(e){for(;e===Os;)Os=br[--wr],br[wr]=null,Bs=br[--wr],br[wr]=null;for(;e===Ga;)Ga=un[--mn],un[mn]=null,Jn=un[--mn],un[mn]=null,Xn=un[--mn],un[mn]=null}var on=null,ln=null,ct=!1,En=null;function Ol(e,t){var n=fn(5,null,null,0);n.elementType="DELETED",n.stateNode=t,n.return=e,t=e.deletions,t===null?(e.deletions=[n],e.flags|=16):t.push(n)}function Bl(e,t){switch(e.tag){case 5:var n=e.type;return t=t.nodeType!==1||n.toLowerCase()!==t.nodeName.toLowerCase()?null:t,t!==null?(e.stateNode=t,on=e,ln=ua(t.firstChild),!0):!1;case 6:return t=e.pendingProps===""||t.nodeType!==3?null:t,t!==null?(e.stateNode=t,on=e,ln=null,!0):!1;case 13:return t=t.nodeType!==8?null:t,t!==null?(n=Ga!==null?{id:Xn,overflow:Jn}:null,e.memoizedState={dehydrated:t,treeContext:n,retryLane:1073741824},n=fn(18,null,null,0),n.stateNode=t,n.return=e,e.child=n,on=e,ln=null,!0):!1;default:return!1}}function Wo(e){return(e.mode&1)!==0&&(e.flags&128)===0}function Uo(e){if(ct){var t=ln;if(t){var n=t;if(!Bl(e,t)){if(Wo(e))throw Error(m(418));t=ua(n.nextSibling);var a=on;t&&Bl(e,t)?Ol(a,n):(e.flags=e.flags&-4097|2,ct=!1,on=e)}}else{if(Wo(e))throw Error(m(418));e.flags=e.flags&-4097|2,ct=!1,on=e}}}function Fl(e){for(e=e.return;e!==null&&e.tag!==5&&e.tag!==3&&e.tag!==13;)e=e.return;on=e}function Fs(e){if(e!==on)return!1;if(!ct)return Fl(e),ct=!0,!1;var t;if((t=e.tag!==3)&&!(t=e.tag!==5)&&(t=e.type,t=t!=="head"&&t!=="body"&&!Do(e.type,e.memoizedProps)),t&&(t=ln)){if(Wo(e))throw jl(),Error(m(418));for(;t;)Ol(e,t),t=ua(t.nextSibling)}if(Fl(e),e.tag===13){if(e=e.memoizedState,e=e!==null?e.dehydrated:null,!e)throw Error(m(317));e:{for(e=e.nextSibling,t=0;e;){if(e.nodeType===8){var n=e.data;if(n==="/$"){if(t===0){ln=ua(e.nextSibling);break e}t--}else n!=="$"&&n!=="$!"&&n!=="$?"||t++}e=e.nextSibling}ln=null}}else ln=on?ua(e.stateNode.nextSibling):null;return!0}function jl(){for(var e=ln;e;)e=ua(e.nextSibling)}function Sr(){ln=on=null,ct=!1}function qo(e){En===null?En=[e]:En.push(e)}var wp=F.ReactCurrentBatchConfig;function ts(e,t,n){if(e=n.ref,e!==null&&typeof e!="function"&&typeof e!="object"){if(n._owner){if(n=n._owner,n){if(n.tag!==1)throw Error(m(309));var a=n.stateNode}if(!a)throw Error(m(147,e));var r=a,s=""+e;return t!==null&&t.ref!==null&&typeof t.ref=="function"&&t.ref._stringRef===s?t.ref:(t=function(l){var d=r.refs;l===null?delete d[s]:d[s]=l},t._stringRef=s,t)}if(typeof e!="string")throw Error(m(284));if(!n._owner)throw Error(m(290,e))}return e}function js(e,t){throw e=Object.prototype.toString.call(t),Error(m(31,e==="[object Object]"?"object with keys {"+Object.keys(t).join(", ")+"}":e))}function Kl(e){var t=e._init;return t(e._payload)}function Gl(e){function t(v,g){if(e){var b=v.deletions;b===null?(v.deletions=[g],v.flags|=16):b.push(g)}}function n(v,g){if(!e)return null;for(;g!==null;)t(v,g),g=g.sibling;return null}function a(v,g){for(v=new Map;g!==null;)g.key!==null?v.set(g.key,g):v.set(g.index,g),g=g.sibling;return v}function r(v,g){return v=Ta(v,g),v.index=0,v.sibling=null,v}function s(v,g,b){return v.index=b,e?(b=v.alternate,b!==null?(b=b.index,b<g?(v.flags|=2,g):b):(v.flags|=2,g)):(v.flags|=1048576,g)}function l(v){return e&&v.alternate===null&&(v.flags|=2),v}function d(v,g,b,D){return g===null||g.tag!==6?(g=Oi(b,v.mode,D),g.return=v,g):(g=r(g,b),g.return=v,g)}function u(v,g,b,D){var ne=b.type;return ne===ce?A(v,g,b.props.children,D,b.key):g!==null&&(g.elementType===ne||typeof ne=="object"&&ne!==null&&ne.$$typeof===Oe&&Kl(ne)===g.type)?(D=r(g,b.props),D.ref=ts(v,g,b),D.return=v,D):(D=co(b.type,b.key,b.props,null,v.mode,D),D.ref=ts(v,g,b),D.return=v,D)}function w(v,g,b,D){return g===null||g.tag!==4||g.stateNode.containerInfo!==b.containerInfo||g.stateNode.implementation!==b.implementation?(g=Bi(b,v.mode,D),g.return=v,g):(g=r(g,b.children||[]),g.return=v,g)}function A(v,g,b,D,ne){return g===null||g.tag!==7?(g=$a(b,v.mode,D,ne),g.return=v,g):(g=r(g,b),g.return=v,g)}function N(v,g,b){if(typeof g=="string"&&g!==""||typeof g=="number")return g=Oi(""+g,v.mode,b),g.return=v,g;if(typeof g=="object"&&g!==null){switch(g.$$typeof){case Q:return b=co(g.type,g.key,g.props,null,v.mode,b),b.ref=ts(v,null,g),b.return=v,b;case le:return g=Bi(g,v.mode,b),g.return=v,g;case Oe:var D=g._init;return N(v,D(g._payload),b)}if(Aa(g)||de(g))return g=$a(g,v.mode,b,null),g.return=v,g;js(v,g)}return null}function _(v,g,b,D){var ne=g!==null?g.key:null;if(typeof b=="string"&&b!==""||typeof b=="number")return ne!==null?null:d(v,g,""+b,D);if(typeof b=="object"&&b!==null){switch(b.$$typeof){case Q:return b.key===ne?u(v,g,b,D):null;case le:return b.key===ne?w(v,g,b,D):null;case Oe:return ne=b._init,_(v,g,ne(b._payload),D)}if(Aa(b)||de(b))return ne!==null?null:A(v,g,b,D,null);js(v,b)}return null}function U(v,g,b,D,ne){if(typeof D=="string"&&D!==""||typeof D=="number")return v=v.get(b)||null,d(g,v,""+D,ne);if(typeof D=="object"&&D!==null){switch(D.$$typeof){case Q:return v=v.get(D.key===null?b:D.key)||null,u(g,v,D,ne);case le:return v=v.get(D.key===null?b:D.key)||null,w(g,v,D,ne);case Oe:var he=D._init;return U(v,g,b,he(D._payload),ne)}if(Aa(D)||de(D))return v=v.get(b)||null,A(g,v,D,ne,null);js(g,D)}return null}function X(v,g,b,D){for(var ne=null,he=null,ge=g,we=g=0,It=null;ge!==null&&we<b.length;we++){ge.index>we?(It=ge,ge=null):It=ge.sibling;var We=_(v,ge,b[we],D);if(We===null){ge===null&&(ge=It);break}e&&ge&&We.alternate===null&&t(v,ge),g=s(We,g,we),he===null?ne=We:he.sibling=We,he=We,ge=It}if(we===b.length)return n(v,ge),ct&&Ha(v,we),ne;if(ge===null){for(;we<b.length;we++)ge=N(v,b[we],D),ge!==null&&(g=s(ge,g,we),he===null?ne=ge:he.sibling=ge,he=ge);return ct&&Ha(v,we),ne}for(ge=a(v,ge);we<b.length;we++)It=U(ge,v,we,b[we],D),It!==null&&(e&&It.alternate!==null&&ge.delete(It.key===null?we:It.key),g=s(It,g,we),he===null?ne=It:he.sibling=It,he=It);return e&&ge.forEach(function(Ca){return t(v,Ca)}),ct&&Ha(v,we),ne}function J(v,g,b,D){var ne=de(b);if(typeof ne!="function")throw Error(m(150));if(b=ne.call(b),b==null)throw Error(m(151));for(var he=ne=null,ge=g,we=g=0,It=null,We=b.next();ge!==null&&!We.done;we++,We=b.next()){ge.index>we?(It=ge,ge=null):It=ge.sibling;var Ca=_(v,ge,We.value,D);if(Ca===null){ge===null&&(ge=It);break}e&&ge&&Ca.alternate===null&&t(v,ge),g=s(Ca,g,we),he===null?ne=Ca:he.sibling=Ca,he=Ca,ge=It}if(We.done)return n(v,ge),ct&&Ha(v,we),ne;if(ge===null){for(;!We.done;we++,We=b.next())We=N(v,We.value,D),We!==null&&(g=s(We,g,we),he===null?ne=We:he.sibling=We,he=We);return ct&&Ha(v,we),ne}for(ge=a(v,ge);!We.done;we++,We=b.next())We=U(ge,v,we,We.value,D),We!==null&&(e&&We.alternate!==null&&ge.delete(We.key===null?we:We.key),g=s(We,g,we),he===null?ne=We:he.sibling=We,he=We);return e&&ge.forEach(function(Zp){return t(v,Zp)}),ct&&Ha(v,we),ne}function ht(v,g,b,D){if(typeof b=="object"&&b!==null&&b.type===ce&&b.key===null&&(b=b.props.children),typeof b=="object"&&b!==null){switch(b.$$typeof){case Q:e:{for(var ne=b.key,he=g;he!==null;){if(he.key===ne){if(ne=b.type,ne===ce){if(he.tag===7){n(v,he.sibling),g=r(he,b.props.children),g.return=v,v=g;break e}}else if(he.elementType===ne||typeof ne=="object"&&ne!==null&&ne.$$typeof===Oe&&Kl(ne)===he.type){n(v,he.sibling),g=r(he,b.props),g.ref=ts(v,he,b),g.return=v,v=g;break e}n(v,he);break}else t(v,he);he=he.sibling}b.type===ce?(g=$a(b.props.children,v.mode,D,b.key),g.return=v,v=g):(D=co(b.type,b.key,b.props,null,v.mode,D),D.ref=ts(v,g,b),D.return=v,v=D)}return l(v);case le:e:{for(he=b.key;g!==null;){if(g.key===he)if(g.tag===4&&g.stateNode.containerInfo===b.containerInfo&&g.stateNode.implementation===b.implementation){n(v,g.sibling),g=r(g,b.children||[]),g.return=v,v=g;break e}else{n(v,g);break}else t(v,g);g=g.sibling}g=Bi(b,v.mode,D),g.return=v,v=g}return l(v);case Oe:return he=b._init,ht(v,g,he(b._payload),D)}if(Aa(b))return X(v,g,b,D);if(de(b))return J(v,g,b,D);js(v,b)}return typeof b=="string"&&b!==""||typeof b=="number"?(b=""+b,g!==null&&g.tag===6?(n(v,g.sibling),g=r(g,b),g.return=v,v=g):(n(v,g),g=Oi(b,v.mode,D),g.return=v,v=g),l(v)):n(v,g)}return ht}var kr=Gl(!0),Hl=Gl(!1),Ks=ma(null),Gs=null,Tr=null,Qo=null;function zo(){Qo=Tr=Gs=null}function Yo(e){var t=Ks.current;it(Ks),e._currentValue=t}function Vo(e,t,n){for(;e!==null;){var a=e.alternate;if((e.childLanes&t)!==t?(e.childLanes|=t,a!==null&&(a.childLanes|=t)):a!==null&&(a.childLanes&t)!==t&&(a.childLanes|=t),e===n)break;e=e.return}}function Cr(e,t){Gs=e,Qo=Tr=null,e=e.dependencies,e!==null&&e.firstContext!==null&&((e.lanes&t)!==0&&(en=!0),e.firstContext=null)}function hn(e){var t=e._currentValue;if(Qo!==e)if(e={context:e,memoizedValue:t,next:null},Tr===null){if(Gs===null)throw Error(m(308));Tr=e,Gs.dependencies={lanes:0,firstContext:e}}else Tr=Tr.next=e;return t}var Wa=null;function $o(e){Wa===null?Wa=[e]:Wa.push(e)}function Wl(e,t,n,a){var r=t.interleaved;return r===null?(n.next=n,$o(t)):(n.next=r.next,r.next=n),t.interleaved=n,Zn(e,a)}function Zn(e,t){e.lanes|=t;var n=e.alternate;for(n!==null&&(n.lanes|=t),n=e,e=e.return;e!==null;)e.childLanes|=t,n=e.alternate,n!==null&&(n.childLanes|=t),n=e,e=e.return;return n.tag===3?n.stateNode:null}var ya=!1;function Xo(e){e.updateQueue={baseState:e.memoizedState,firstBaseUpdate:null,lastBaseUpdate:null,shared:{pending:null,interleaved:null,lanes:0},effects:null}}function Ul(e,t){e=e.updateQueue,t.updateQueue===e&&(t.updateQueue={baseState:e.baseState,firstBaseUpdate:e.firstBaseUpdate,lastBaseUpdate:e.lastBaseUpdate,shared:e.shared,effects:e.effects})}function ea(e,t){return{eventTime:e,lane:t,tag:0,payload:null,callback:null,next:null}}function fa(e,t,n){var a=e.updateQueue;if(a===null)return null;if(a=a.shared,(Ke&2)!==0){var r=a.pending;return r===null?t.next=t:(t.next=r.next,r.next=t),a.pending=t,Zn(e,n)}return r=a.interleaved,r===null?(t.next=t,$o(a)):(t.next=r.next,r.next=t),a.interleaved=t,Zn(e,n)}function Hs(e,t,n){if(t=t.updateQueue,t!==null&&(t=t.shared,(n&4194240)!==0)){var a=t.lanes;a&=e.pendingLanes,n|=a,t.lanes=n,lt(e,n)}}function ql(e,t){var n=e.updateQueue,a=e.alternate;if(a!==null&&(a=a.updateQueue,n===a)){var r=null,s=null;if(n=n.firstBaseUpdate,n!==null){do{var l={eventTime:n.eventTime,lane:n.lane,tag:n.tag,payload:n.payload,callback:n.callback,next:null};s===null?r=s=l:s=s.next=l,n=n.next}while(n!==null);s===null?r=s=t:s=s.next=t}else r=s=t;n={baseState:a.baseState,firstBaseUpdate:r,lastBaseUpdate:s,shared:a.shared,effects:a.effects},e.updateQueue=n;return}e=n.lastBaseUpdate,e===null?n.firstBaseUpdate=t:e.next=t,n.lastBaseUpdate=t}function Ws(e,t,n,a){var r=e.updateQueue;ya=!1;var s=r.firstBaseUpdate,l=r.lastBaseUpdate,d=r.shared.pending;if(d!==null){r.shared.pending=null;var u=d,w=u.next;u.next=null,l===null?s=w:l.next=w,l=u;var A=e.alternate;A!==null&&(A=A.updateQueue,d=A.lastBaseUpdate,d!==l&&(d===null?A.firstBaseUpdate=w:d.next=w,A.lastBaseUpdate=u))}if(s!==null){var N=r.baseState;l=0,A=w=u=null,d=s;do{var _=d.lane,U=d.eventTime;if((a&_)===_){A!==null&&(A=A.next={eventTime:U,lane:0,tag:d.tag,payload:d.payload,callback:d.callback,next:null});e:{var X=e,J=d;switch(_=t,U=n,J.tag){case 1:if(X=J.payload,typeof X=="function"){N=X.call(U,N,_);break e}N=X;break e;case 3:X.flags=X.flags&-65537|128;case 0:if(X=J.payload,_=typeof X=="function"?X.call(U,N,_):X,_==null)break e;N=R({},N,_);break e;case 2:ya=!0}}d.callback!==null&&d.lane!==0&&(e.flags|=64,_=r.effects,_===null?r.effects=[d]:_.push(d))}else U={eventTime:U,lane:_,tag:d.tag,payload:d.payload,callback:d.callback,next:null},A===null?(w=A=U,u=N):A=A.next=U,l|=_;if(d=d.next,d===null){if(d=r.shared.pending,d===null)break;_=d,d=_.next,_.next=null,r.lastBaseUpdate=_,r.shared.pending=null}}while(!0);if(A===null&&(u=N),r.baseState=u,r.firstBaseUpdate=w,r.lastBaseUpdate=A,t=r.shared.interleaved,t!==null){r=t;do l|=r.lane,r=r.next;while(r!==t)}else s===null&&(r.shared.lanes=0);Qa|=l,e.lanes=l,e.memoizedState=N}}function Ql(e,t,n){if(e=t.effects,t.effects=null,e!==null)for(t=0;t<e.length;t++){var a=e[t],r=a.callback;if(r!==null){if(a.callback=null,a=n,typeof r!="function")throw Error(m(191,r));r.call(a)}}}var ns={},Fn=ma(ns),as=ma(ns),rs=ma(ns);function Ua(e){if(e===ns)throw Error(m(174));return e}function Jo(e,t){switch(rt(rs,t),rt(as,e),rt(Fn,ns),e=t.nodeType,e){case 9:case 11:t=(t=t.documentElement)?t.namespaceURI:rn(null,"");break;default:e=e===8?t.parentNode:t,t=e.namespaceURI||null,e=e.tagName,t=rn(t,e)}it(Fn),rt(Fn,t)}function Er(){it(Fn),it(as),it(rs)}function zl(e){Ua(rs.current);var t=Ua(Fn.current),n=rn(t,e.type);t!==n&&(rt(as,e),rt(Fn,n))}function Zo(e){as.current===e&&(it(Fn),it(as))}var dt=ma(0);function Us(e){for(var t=e;t!==null;){if(t.tag===13){var n=t.memoizedState;if(n!==null&&(n=n.dehydrated,n===null||n.data==="$?"||n.data==="$!"))return t}else if(t.tag===19&&t.memoizedProps.revealOrder!==void 0){if((t.flags&128)!==0)return t}else if(t.child!==null){t.child.return=t,t=t.child;continue}if(t===e)break;for(;t.sibling===null;){if(t.return===null||t.return===e)return null;t=t.return}t.sibling.return=t.return,t=t.sibling}return null}var ei=[];function ti(){for(var e=0;e<ei.length;e++)ei[e]._workInProgressVersionPrimary=null;ei.length=0}var qs=F.ReactCurrentDispatcher,ni=F.ReactCurrentBatchConfig,qa=0,pt=null,St=null,_t=null,Qs=!1,ss=!1,os=0,Sp=0;function Kt(){throw Error(m(321))}function ai(e,t){if(t===null)return!1;for(var n=0;n<t.length&&n<e.length;n++)if(!Cn(e[n],t[n]))return!1;return!0}function ri(e,t,n,a,r,s){if(qa=s,pt=t,t.memoizedState=null,t.updateQueue=null,t.lanes=0,qs.current=e===null||e.memoizedState===null?Ep:_p,e=n(a,r),ss){s=0;do{if(ss=!1,os=0,25<=s)throw Error(m(301));s+=1,_t=St=null,t.updateQueue=null,qs.current=Ap,e=n(a,r)}while(ss)}if(qs.current=Vs,t=St!==null&&St.next!==null,qa=0,_t=St=pt=null,Qs=!1,t)throw Error(m(300));return e}function si(){var e=os!==0;return os=0,e}function jn(){var e={memoizedState:null,baseState:null,baseQueue:null,queue:null,next:null};return _t===null?pt.memoizedState=_t=e:_t=_t.next=e,_t}function gn(){if(St===null){var e=pt.alternate;e=e!==null?e.memoizedState:null}else e=St.next;var t=_t===null?pt.memoizedState:_t.next;if(t!==null)_t=t,St=e;else{if(e===null)throw Error(m(310));St=e,e={memoizedState:St.memoizedState,baseState:St.baseState,baseQueue:St.baseQueue,queue:St.queue,next:null},_t===null?pt.memoizedState=_t=e:_t=_t.next=e}return _t}function is(e,t){return typeof t=="function"?t(e):t}function oi(e){var t=gn(),n=t.queue;if(n===null)throw Error(m(311));n.lastRenderedReducer=e;var a=St,r=a.baseQueue,s=n.pending;if(s!==null){if(r!==null){var l=r.next;r.next=s.next,s.next=l}a.baseQueue=r=s,n.pending=null}if(r!==null){s=r.next,a=a.baseState;var d=l=null,u=null,w=s;do{var A=w.lane;if((qa&A)===A)u!==null&&(u=u.next={lane:0,action:w.action,hasEagerState:w.hasEagerState,eagerState:w.eagerState,next:null}),a=w.hasEagerState?w.eagerState:e(a,w.action);else{var N={lane:A,action:w.action,hasEagerState:w.hasEagerState,eagerState:w.eagerState,next:null};u===null?(d=u=N,l=a):u=u.next=N,pt.lanes|=A,Qa|=A}w=w.next}while(w!==null&&w!==s);u===null?l=a:u.next=d,Cn(a,t.memoizedState)||(en=!0),t.memoizedState=a,t.baseState=l,t.baseQueue=u,n.lastRenderedState=a}if(e=n.interleaved,e!==null){r=e;do s=r.lane,pt.lanes|=s,Qa|=s,r=r.next;while(r!==e)}else r===null&&(n.lanes=0);return[t.memoizedState,n.dispatch]}function ii(e){var t=gn(),n=t.queue;if(n===null)throw Error(m(311));n.lastRenderedReducer=e;var a=n.dispatch,r=n.pending,s=t.memoizedState;if(r!==null){n.pending=null;var l=r=r.next;do s=e(s,l.action),l=l.next;while(l!==r);Cn(s,t.memoizedState)||(en=!0),t.memoizedState=s,t.baseQueue===null&&(t.baseState=s),n.lastRenderedState=s}return[s,a]}function Yl(){}function Vl(e,t){var n=pt,a=gn(),r=t(),s=!Cn(a.memoizedState,r);if(s&&(a.memoizedState=r,en=!0),a=a.queue,li(Jl.bind(null,n,a,e),[e]),a.getSnapshot!==t||s||_t!==null&&_t.memoizedState.tag&1){if(n.flags|=2048,ls(9,Xl.bind(null,n,a,r,t),void 0,null),At===null)throw Error(m(349));(qa&30)!==0||$l(n,t,r)}return r}function $l(e,t,n){e.flags|=16384,e={getSnapshot:t,value:n},t=pt.updateQueue,t===null?(t={lastEffect:null,stores:null},pt.updateQueue=t,t.stores=[e]):(n=t.stores,n===null?t.stores=[e]:n.push(e))}function Xl(e,t,n,a){t.value=n,t.getSnapshot=a,Zl(t)&&ec(e)}function Jl(e,t,n){return n(function(){Zl(t)&&ec(e)})}function Zl(e){var t=e.getSnapshot;e=e.value;try{var n=t();return!Cn(e,n)}catch{return!0}}function ec(e){var t=Zn(e,1);t!==null&&Ln(t,e,1,-1)}function tc(e){var t=jn();return typeof e=="function"&&(e=e()),t.memoizedState=t.baseState=e,e={pending:null,interleaved:null,lanes:0,dispatch:null,lastRenderedReducer:is,lastRenderedState:e},t.queue=e,e=e.dispatch=Cp.bind(null,pt,e),[t.memoizedState,e]}function ls(e,t,n,a){return e={tag:e,create:t,destroy:n,deps:a,next:null},t=pt.updateQueue,t===null?(t={lastEffect:null,stores:null},pt.updateQueue=t,t.lastEffect=e.next=e):(n=t.lastEffect,n===null?t.lastEffect=e.next=e:(a=n.next,n.next=e,e.next=a,t.lastEffect=e)),e}function nc(){return gn().memoizedState}function zs(e,t,n,a){var r=jn();pt.flags|=e,r.memoizedState=ls(1|t,n,void 0,a===void 0?null:a)}function Ys(e,t,n,a){var r=gn();a=a===void 0?null:a;var s=void 0;if(St!==null){var l=St.memoizedState;if(s=l.destroy,a!==null&&ai(a,l.deps)){r.memoizedState=ls(t,n,s,a);return}}pt.flags|=e,r.memoizedState=ls(1|t,n,s,a)}function ac(e,t){return zs(8390656,8,e,t)}function li(e,t){return Ys(2048,8,e,t)}function rc(e,t){return Ys(4,2,e,t)}function sc(e,t){return Ys(4,4,e,t)}function oc(e,t){if(typeof t=="function")return e=e(),t(e),function(){t(null)};if(t!=null)return e=e(),t.current=e,function(){t.current=null}}function ic(e,t,n){return n=n!=null?n.concat([e]):null,Ys(4,4,oc.bind(null,t,e),n)}function ci(){}function lc(e,t){var n=gn();t=t===void 0?null:t;var a=n.memoizedState;return a!==null&&t!==null&&ai(t,a[1])?a[0]:(n.memoizedState=[e,t],e)}function cc(e,t){var n=gn();t=t===void 0?null:t;var a=n.memoizedState;return a!==null&&t!==null&&ai(t,a[1])?a[0]:(e=e(),n.memoizedState=[e,t],e)}function dc(e,t,n){return(qa&21)===0?(e.baseState&&(e.baseState=!1,en=!0),e.memoizedState=n):(Cn(n,t)||(n=qe(),pt.lanes|=n,Qa|=n,e.baseState=!0),t)}function kp(e,t){var n=be;be=n!==0&&4>n?n:4,e(!0);var a=ni.transition;ni.transition={};try{e(!1),t()}finally{be=n,ni.transition=a}}function pc(){return gn().memoizedState}function Tp(e,t,n){var a=Sa(e);if(n={lane:a,action:n,hasEagerState:!1,eagerState:null,next:null},uc(e))mc(t,n);else if(n=Wl(e,t,n,a),n!==null){var r=$t();Ln(n,e,a,r),hc(n,t,a)}}function Cp(e,t,n){var a=Sa(e),r={lane:a,action:n,hasEagerState:!1,eagerState:null,next:null};if(uc(e))mc(t,r);else{var s=e.alternate;if(e.lanes===0&&(s===null||s.lanes===0)&&(s=t.lastRenderedReducer,s!==null))try{var l=t.lastRenderedState,d=s(l,n);if(r.hasEagerState=!0,r.eagerState=d,Cn(d,l)){var u=t.interleaved;u===null?(r.next=r,$o(t)):(r.next=u.next,u.next=r),t.interleaved=r;return}}catch{}finally{}n=Wl(e,t,r,a),n!==null&&(r=$t(),Ln(n,e,a,r),hc(n,t,a))}}function uc(e){var t=e.alternate;return e===pt||t!==null&&t===pt}function mc(e,t){ss=Qs=!0;var n=e.pending;n===null?t.next=t:(t.next=n.next,n.next=t),e.pending=t}function hc(e,t,n){if((n&4194240)!==0){var a=t.lanes;a&=e.pendingLanes,n|=a,t.lanes=n,lt(e,n)}}var Vs={readContext:hn,useCallback:Kt,useContext:Kt,useEffect:Kt,useImperativeHandle:Kt,useInsertionEffect:Kt,useLayoutEffect:Kt,useMemo:Kt,useReducer:Kt,useRef:Kt,useState:Kt,useDebugValue:Kt,useDeferredValue:Kt,useTransition:Kt,useMutableSource:Kt,useSyncExternalStore:Kt,useId:Kt,unstable_isNewReconciler:!1},Ep={readContext:hn,useCallback:function(e,t){return jn().memoizedState=[e,t===void 0?null:t],e},useContext:hn,useEffect:ac,useImperativeHandle:function(e,t,n){return n=n!=null?n.concat([e]):null,zs(4194308,4,oc.bind(null,t,e),n)},useLayoutEffect:function(e,t){return zs(4194308,4,e,t)},useInsertionEffect:function(e,t){return zs(4,2,e,t)},useMemo:function(e,t){var n=jn();return t=t===void 0?null:t,e=e(),n.memoizedState=[e,t],e},useReducer:function(e,t,n){var a=jn();return t=n!==void 0?n(t):t,a.memoizedState=a.baseState=t,e={pending:null,interleaved:null,lanes:0,dispatch:null,lastRenderedReducer:e,lastRenderedState:t},a.queue=e,e=e.dispatch=Tp.bind(null,pt,e),[a.memoizedState,e]},useRef:function(e){var t=jn();return e={current:e},t.memoizedState=e},useState:tc,useDebugValue:ci,useDeferredValue:function(e){return jn().memoizedState=e},useTransition:function(){var e=tc(!1),t=e[0];return e=kp.bind(null,e[1]),jn().memoizedState=e,[t,e]},useMutableSource:function(){},useSyncExternalStore:function(e,t,n){var a=pt,r=jn();if(ct){if(n===void 0)throw Error(m(407));n=n()}else{if(n=t(),At===null)throw Error(m(349));(qa&30)!==0||$l(a,t,n)}r.memoizedState=n;var s={value:n,getSnapshot:t};return r.queue=s,ac(Jl.bind(null,a,s,e),[e]),a.flags|=2048,ls(9,Xl.bind(null,a,s,n,t),void 0,null),n},useId:function(){var e=jn(),t=At.identifierPrefix;if(ct){var n=Jn,a=Xn;n=(a&~(1<<32-fe(a)-1)).toString(32)+n,t=":"+t+"R"+n,n=os++,0<n&&(t+="H"+n.toString(32)),t+=":"}else n=Sp++,t=":"+t+"r"+n.toString(32)+":";return e.memoizedState=t},unstable_isNewReconciler:!1},_p={readContext:hn,useCallback:lc,useContext:hn,useEffect:li,useImperativeHandle:ic,useInsertionEffect:rc,useLayoutEffect:sc,useMemo:cc,useReducer:oi,useRef:nc,useState:function(){return oi(is)},useDebugValue:ci,useDeferredValue:function(e){var t=gn();return dc(t,St.memoizedState,e)},useTransition:function(){var e=oi(is)[0],t=gn().memoizedState;return[e,t]},useMutableSource:Yl,useSyncExternalStore:Vl,useId:pc,unstable_isNewReconciler:!1},Ap={readContext:hn,useCallback:lc,useContext:hn,useEffect:li,useImperativeHandle:ic,useInsertionEffect:rc,useLayoutEffect:sc,useMemo:cc,useReducer:ii,useRef:nc,useState:function(){return ii(is)},useDebugValue:ci,useDeferredValue:function(e){var t=gn();return St===null?t.memoizedState=e:dc(t,St.memoizedState,e)},useTransition:function(){var e=ii(is)[0],t=gn().memoizedState;return[e,t]},useMutableSource:Yl,useSyncExternalStore:Vl,useId:pc,unstable_isNewReconciler:!1};function _n(e,t){if(e&&e.defaultProps){t=R({},t),e=e.defaultProps;for(var n in e)t[n]===void 0&&(t[n]=e[n]);return t}return t}function di(e,t,n,a){t=e.memoizedState,n=n(a,t),n=n==null?t:R({},t,n),e.memoizedState=n,e.lanes===0&&(e.updateQueue.baseState=n)}var $s={isMounted:function(e){return(e=e._reactInternals)?pn(e)===e:!1},enqueueSetState:function(e,t,n){e=e._reactInternals;var a=$t(),r=Sa(e),s=ea(a,r);s.payload=t,n!=null&&(s.callback=n),t=fa(e,s,r),t!==null&&(Ln(t,e,r,a),Hs(t,e,r))},enqueueReplaceState:function(e,t,n){e=e._reactInternals;var a=$t(),r=Sa(e),s=ea(a,r);s.tag=1,s.payload=t,n!=null&&(s.callback=n),t=fa(e,s,r),t!==null&&(Ln(t,e,r,a),Hs(t,e,r))},enqueueForceUpdate:function(e,t){e=e._reactInternals;var n=$t(),a=Sa(e),r=ea(n,a);r.tag=2,t!=null&&(r.callback=t),t=fa(e,r,a),t!==null&&(Ln(t,e,a,n),Hs(t,e,a))}};function gc(e,t,n,a,r,s,l){return e=e.stateNode,typeof e.shouldComponentUpdate=="function"?e.shouldComponentUpdate(a,s,l):t.prototype&&t.prototype.isPureReactComponent?!Yr(n,a)||!Yr(r,s):!0}function yc(e,t,n){var a=!1,r=ha,s=t.contextType;return typeof s=="object"&&s!==null?s=hn(s):(r=Zt(t)?Ka:jt.current,a=t.contextTypes,s=(a=a!=null)?vr(e,r):ha),t=new t(n,s),e.memoizedState=t.state!==null&&t.state!==void 0?t.state:null,t.updater=$s,e.stateNode=t,t._reactInternals=e,a&&(e=e.stateNode,e.__reactInternalMemoizedUnmaskedChildContext=r,e.__reactInternalMemoizedMaskedChildContext=s),t}function fc(e,t,n,a){e=t.state,typeof t.componentWillReceiveProps=="function"&&t.componentWillReceiveProps(n,a),typeof t.UNSAFE_componentWillReceiveProps=="function"&&t.UNSAFE_componentWillReceiveProps(n,a),t.state!==e&&$s.enqueueReplaceState(t,t.state,null)}function pi(e,t,n,a){var r=e.stateNode;r.props=n,r.state=e.memoizedState,r.refs={},Xo(e);var s=t.contextType;typeof s=="object"&&s!==null?r.context=hn(s):(s=Zt(t)?Ka:jt.current,r.context=vr(e,s)),r.state=e.memoizedState,s=t.getDerivedStateFromProps,typeof s=="function"&&(di(e,t,s,n),r.state=e.memoizedState),typeof t.getDerivedStateFromProps=="function"||typeof r.getSnapshotBeforeUpdate=="function"||typeof r.UNSAFE_componentWillMount!="function"&&typeof r.componentWillMount!="function"||(t=r.state,typeof r.componentWillMount=="function"&&r.componentWillMount(),typeof r.UNSAFE_componentWillMount=="function"&&r.UNSAFE_componentWillMount(),t!==r.state&&$s.enqueueReplaceState(r,r.state,null),Ws(e,n,r,a),r.state=e.memoizedState),typeof r.componentDidMount=="function"&&(e.flags|=4194308)}function _r(e,t){try{var n="",a=t;do n+=oe(a),a=a.return;while(a);var r=n}catch(s){r=`
Error generating stack: `+s.message+`
`+s.stack}return{value:e,source:t,stack:r,digest:null}}function ui(e,t,n){return{value:e,source:null,stack:n??null,digest:t??null}}function mi(e,t){try{console.error(t.value)}catch(n){setTimeout(function(){throw n})}}var Ip=typeof WeakMap=="function"?WeakMap:Map;function vc(e,t,n){n=ea(-1,n),n.tag=3,n.payload={element:null};var a=t.value;return n.callback=function(){ao||(ao=!0,Ii=a),mi(e,t)},n}function bc(e,t,n){n=ea(-1,n),n.tag=3;var a=e.type.getDerivedStateFromError;if(typeof a=="function"){var r=t.value;n.payload=function(){return a(r)},n.callback=function(){mi(e,t)}}var s=e.stateNode;return s!==null&&typeof s.componentDidCatch=="function"&&(n.callback=function(){mi(e,t),typeof a!="function"&&(ba===null?ba=new Set([this]):ba.add(this));var l=t.stack;this.componentDidCatch(t.value,{componentStack:l!==null?l:""})}),n}function wc(e,t,n){var a=e.pingCache;if(a===null){a=e.pingCache=new Ip;var r=new Set;a.set(t,r)}else r=a.get(t),r===void 0&&(r=new Set,a.set(t,r));r.has(n)||(r.add(n),e=Hp.bind(null,e,t,n),t.then(e,e))}function Sc(e){do{var t;if((t=e.tag===13)&&(t=e.memoizedState,t=t!==null?t.dehydrated!==null:!0),t)return e;e=e.return}while(e!==null);return null}function kc(e,t,n,a,r){return(e.mode&1)===0?(e===t?e.flags|=65536:(e.flags|=128,n.flags|=131072,n.flags&=-52805,n.tag===1&&(n.alternate===null?n.tag=17:(t=ea(-1,1),t.tag=2,fa(n,t,1))),n.lanes|=1),e):(e.flags|=65536,e.lanes=r,e)}var Lp=F.ReactCurrentOwner,en=!1;function Vt(e,t,n,a){t.child=e===null?Hl(t,null,n,a):kr(t,e.child,n,a)}function Tc(e,t,n,a,r){n=n.render;var s=t.ref;return Cr(t,r),a=ri(e,t,n,a,s,r),n=si(),e!==null&&!en?(t.updateQueue=e.updateQueue,t.flags&=-2053,e.lanes&=~r,ta(e,t,r)):(ct&&n&&Go(t),t.flags|=1,Vt(e,t,a,r),t.child)}function Cc(e,t,n,a,r){if(e===null){var s=n.type;return typeof s=="function"&&!Di(s)&&s.defaultProps===void 0&&n.compare===null&&n.defaultProps===void 0?(t.tag=15,t.type=s,Ec(e,t,s,a,r)):(e=co(n.type,null,a,t,t.mode,r),e.ref=t.ref,e.return=t,t.child=e)}if(s=e.child,(e.lanes&r)===0){var l=s.memoizedProps;if(n=n.compare,n=n!==null?n:Yr,n(l,a)&&e.ref===t.ref)return ta(e,t,r)}return t.flags|=1,e=Ta(s,a),e.ref=t.ref,e.return=t,t.child=e}function Ec(e,t,n,a,r){if(e!==null){var s=e.memoizedProps;if(Yr(s,a)&&e.ref===t.ref)if(en=!1,t.pendingProps=a=s,(e.lanes&r)!==0)(e.flags&131072)!==0&&(en=!0);else return t.lanes=e.lanes,ta(e,t,r)}return hi(e,t,n,a,r)}function _c(e,t,n){var a=t.pendingProps,r=a.children,s=e!==null?e.memoizedState:null;if(a.mode==="hidden")if((t.mode&1)===0)t.memoizedState={baseLanes:0,cachePool:null,transitions:null},rt(Ir,cn),cn|=n;else{if((n&1073741824)===0)return e=s!==null?s.baseLanes|n:n,t.lanes=t.childLanes=1073741824,t.memoizedState={baseLanes:e,cachePool:null,transitions:null},t.updateQueue=null,rt(Ir,cn),cn|=e,null;t.memoizedState={baseLanes:0,cachePool:null,transitions:null},a=s!==null?s.baseLanes:n,rt(Ir,cn),cn|=a}else s!==null?(a=s.baseLanes|n,t.memoizedState=null):a=n,rt(Ir,cn),cn|=a;return Vt(e,t,r,n),t.child}function Ac(e,t){var n=t.ref;(e===null&&n!==null||e!==null&&e.ref!==n)&&(t.flags|=512,t.flags|=2097152)}function hi(e,t,n,a,r){var s=Zt(n)?Ka:jt.current;return s=vr(t,s),Cr(t,r),n=ri(e,t,n,a,s,r),a=si(),e!==null&&!en?(t.updateQueue=e.updateQueue,t.flags&=-2053,e.lanes&=~r,ta(e,t,r)):(ct&&a&&Go(t),t.flags|=1,Vt(e,t,n,r),t.child)}function Ic(e,t,n,a,r){if(Zt(n)){var s=!0;Ms(t)}else s=!1;if(Cr(t,r),t.stateNode===null)Js(e,t),yc(t,n,a),pi(t,n,a,r),a=!0;else if(e===null){var l=t.stateNode,d=t.memoizedProps;l.props=d;var u=l.context,w=n.contextType;typeof w=="object"&&w!==null?w=hn(w):(w=Zt(n)?Ka:jt.current,w=vr(t,w));var A=n.getDerivedStateFromProps,N=typeof A=="function"||typeof l.getSnapshotBeforeUpdate=="function";N||typeof l.UNSAFE_componentWillReceiveProps!="function"&&typeof l.componentWillReceiveProps!="function"||(d!==a||u!==w)&&fc(t,l,a,w),ya=!1;var _=t.memoizedState;l.state=_,Ws(t,a,l,r),u=t.memoizedState,d!==a||_!==u||Jt.current||ya?(typeof A=="function"&&(di(t,n,A,a),u=t.memoizedState),(d=ya||gc(t,n,d,a,_,u,w))?(N||typeof l.UNSAFE_componentWillMount!="function"&&typeof l.componentWillMount!="function"||(typeof l.componentWillMount=="function"&&l.componentWillMount(),typeof l.UNSAFE_componentWillMount=="function"&&l.UNSAFE_componentWillMount()),typeof l.componentDidMount=="function"&&(t.flags|=4194308)):(typeof l.componentDidMount=="function"&&(t.flags|=4194308),t.memoizedProps=a,t.memoizedState=u),l.props=a,l.state=u,l.context=w,a=d):(typeof l.componentDidMount=="function"&&(t.flags|=4194308),a=!1)}else{l=t.stateNode,Ul(e,t),d=t.memoizedProps,w=t.type===t.elementType?d:_n(t.type,d),l.props=w,N=t.pendingProps,_=l.context,u=n.contextType,typeof u=="object"&&u!==null?u=hn(u):(u=Zt(n)?Ka:jt.current,u=vr(t,u));var U=n.getDerivedStateFromProps;(A=typeof U=="function"||typeof l.getSnapshotBeforeUpdate=="function")||typeof l.UNSAFE_componentWillReceiveProps!="function"&&typeof l.componentWillReceiveProps!="function"||(d!==N||_!==u)&&fc(t,l,a,u),ya=!1,_=t.memoizedState,l.state=_,Ws(t,a,l,r);var X=t.memoizedState;d!==N||_!==X||Jt.current||ya?(typeof U=="function"&&(di(t,n,U,a),X=t.memoizedState),(w=ya||gc(t,n,w,a,_,X,u)||!1)?(A||typeof l.UNSAFE_componentWillUpdate!="function"&&typeof l.componentWillUpdate!="function"||(typeof l.componentWillUpdate=="function"&&l.componentWillUpdate(a,X,u),typeof l.UNSAFE_componentWillUpdate=="function"&&l.UNSAFE_componentWillUpdate(a,X,u)),typeof l.componentDidUpdate=="function"&&(t.flags|=4),typeof l.getSnapshotBeforeUpdate=="function"&&(t.flags|=1024)):(typeof l.componentDidUpdate!="function"||d===e.memoizedProps&&_===e.memoizedState||(t.flags|=4),typeof l.getSnapshotBeforeUpdate!="function"||d===e.memoizedProps&&_===e.memoizedState||(t.flags|=1024),t.memoizedProps=a,t.memoizedState=X),l.props=a,l.state=X,l.context=u,a=w):(typeof l.componentDidUpdate!="function"||d===e.memoizedProps&&_===e.memoizedState||(t.flags|=4),typeof l.getSnapshotBeforeUpdate!="function"||d===e.memoizedProps&&_===e.memoizedState||(t.flags|=1024),a=!1)}return gi(e,t,n,a,s,r)}function gi(e,t,n,a,r,s){Ac(e,t);var l=(t.flags&128)!==0;if(!a&&!l)return r&&Pl(t,n,!1),ta(e,t,s);a=t.stateNode,Lp.current=t;var d=l&&typeof n.getDerivedStateFromError!="function"?null:a.render();return t.flags|=1,e!==null&&l?(t.child=kr(t,e.child,null,s),t.child=kr(t,null,d,s)):Vt(e,t,d,s),t.memoizedState=a.state,r&&Pl(t,n,!0),t.child}function Lc(e){var t=e.stateNode;t.pendingContext?Nl(e,t.pendingContext,t.pendingContext!==t.context):t.context&&Nl(e,t.context,!1),Jo(e,t.containerInfo)}function xc(e,t,n,a,r){return Sr(),qo(r),t.flags|=256,Vt(e,t,n,a),t.child}var yi={dehydrated:null,treeContext:null,retryLane:0};function fi(e){return{baseLanes:e,cachePool:null,transitions:null}}function Nc(e,t,n){var a=t.pendingProps,r=dt.current,s=!1,l=(t.flags&128)!==0,d;if((d=l)||(d=e!==null&&e.memoizedState===null?!1:(r&2)!==0),d?(s=!0,t.flags&=-129):(e===null||e.memoizedState!==null)&&(r|=1),rt(dt,r&1),e===null)return Uo(t),e=t.memoizedState,e!==null&&(e=e.dehydrated,e!==null)?((t.mode&1)===0?t.lanes=1:e.data==="$!"?t.lanes=8:t.lanes=1073741824,null):(l=a.children,e=a.fallback,s?(a=t.mode,s=t.child,l={mode:"hidden",children:l},(a&1)===0&&s!==null?(s.childLanes=0,s.pendingProps=l):s=po(l,a,0,null),e=$a(e,a,n,null),s.return=t,e.return=t,s.sibling=e,t.child=s,t.child.memoizedState=fi(n),t.memoizedState=yi,e):vi(t,l));if(r=e.memoizedState,r!==null&&(d=r.dehydrated,d!==null))return xp(e,t,l,a,d,r,n);if(s){s=a.fallback,l=t.mode,r=e.child,d=r.sibling;var u={mode:"hidden",children:a.children};return(l&1)===0&&t.child!==r?(a=t.child,a.childLanes=0,a.pendingProps=u,t.deletions=null):(a=Ta(r,u),a.subtreeFlags=r.subtreeFlags&14680064),d!==null?s=Ta(d,s):(s=$a(s,l,n,null),s.flags|=2),s.return=t,a.return=t,a.sibling=s,t.child=a,a=s,s=t.child,l=e.child.memoizedState,l=l===null?fi(n):{baseLanes:l.baseLanes|n,cachePool:null,transitions:l.transitions},s.memoizedState=l,s.childLanes=e.childLanes&~n,t.memoizedState=yi,a}return s=e.child,e=s.sibling,a=Ta(s,{mode:"visible",children:a.children}),(t.mode&1)===0&&(a.lanes=n),a.return=t,a.sibling=null,e!==null&&(n=t.deletions,n===null?(t.deletions=[e],t.flags|=16):n.push(e)),t.child=a,t.memoizedState=null,a}function vi(e,t){return t=po({mode:"visible",children:t},e.mode,0,null),t.return=e,e.child=t}function Xs(e,t,n,a){return a!==null&&qo(a),kr(t,e.child,null,n),e=vi(t,t.pendingProps.children),e.flags|=2,t.memoizedState=null,e}function xp(e,t,n,a,r,s,l){if(n)return t.flags&256?(t.flags&=-257,a=ui(Error(m(422))),Xs(e,t,l,a)):t.memoizedState!==null?(t.child=e.child,t.flags|=128,null):(s=a.fallback,r=t.mode,a=po({mode:"visible",children:a.children},r,0,null),s=$a(s,r,l,null),s.flags|=2,a.return=t,s.return=t,a.sibling=s,t.child=a,(t.mode&1)!==0&&kr(t,e.child,null,l),t.child.memoizedState=fi(l),t.memoizedState=yi,s);if((t.mode&1)===0)return Xs(e,t,l,null);if(r.data==="$!"){if(a=r.nextSibling&&r.nextSibling.dataset,a)var d=a.dgst;return a=d,s=Error(m(419)),a=ui(s,a,void 0),Xs(e,t,l,a)}if(d=(l&e.childLanes)!==0,en||d){if(a=At,a!==null){switch(l&-l){case 4:r=2;break;case 16:r=8;break;case 64:case 128:case 256:case 512:case 1024:case 2048:case 4096:case 8192:case 16384:case 32768:case 65536:case 131072:case 262144:case 524288:case 1048576:case 2097152:case 4194304:case 8388608:case 16777216:case 33554432:case 67108864:r=32;break;case 536870912:r=268435456;break;default:r=0}r=(r&(a.suspendedLanes|l))!==0?0:r,r!==0&&r!==s.retryLane&&(s.retryLane=r,Zn(e,r),Ln(a,e,r,-1))}return Mi(),a=ui(Error(m(421))),Xs(e,t,l,a)}return r.data==="$?"?(t.flags|=128,t.child=e.child,t=Wp.bind(null,e),r._reactRetry=t,null):(e=s.treeContext,ln=ua(r.nextSibling),on=t,ct=!0,En=null,e!==null&&(un[mn++]=Xn,un[mn++]=Jn,un[mn++]=Ga,Xn=e.id,Jn=e.overflow,Ga=t),t=vi(t,a.children),t.flags|=4096,t)}function Rc(e,t,n){e.lanes|=t;var a=e.alternate;a!==null&&(a.lanes|=t),Vo(e.return,t,n)}function bi(e,t,n,a,r){var s=e.memoizedState;s===null?e.memoizedState={isBackwards:t,rendering:null,renderingStartTime:0,last:a,tail:n,tailMode:r}:(s.isBackwards=t,s.rendering=null,s.renderingStartTime=0,s.last=a,s.tail=n,s.tailMode=r)}function Pc(e,t,n){var a=t.pendingProps,r=a.revealOrder,s=a.tail;if(Vt(e,t,a.children,n),a=dt.current,(a&2)!==0)a=a&1|2,t.flags|=128;else{if(e!==null&&(e.flags&128)!==0)e:for(e=t.child;e!==null;){if(e.tag===13)e.memoizedState!==null&&Rc(e,n,t);else if(e.tag===19)Rc(e,n,t);else if(e.child!==null){e.child.return=e,e=e.child;continue}if(e===t)break e;for(;e.sibling===null;){if(e.return===null||e.return===t)break e;e=e.return}e.sibling.return=e.return,e=e.sibling}a&=1}if(rt(dt,a),(t.mode&1)===0)t.memoizedState=null;else switch(r){case"forwards":for(n=t.child,r=null;n!==null;)e=n.alternate,e!==null&&Us(e)===null&&(r=n),n=n.sibling;n=r,n===null?(r=t.child,t.child=null):(r=n.sibling,n.sibling=null),bi(t,!1,r,n,s);break;case"backwards":for(n=null,r=t.child,t.child=null;r!==null;){if(e=r.alternate,e!==null&&Us(e)===null){t.child=r;break}e=r.sibling,r.sibling=n,n=r,r=e}bi(t,!0,n,null,s);break;case"together":bi(t,!1,null,null,void 0);break;default:t.memoizedState=null}return t.child}function Js(e,t){(t.mode&1)===0&&e!==null&&(e.alternate=null,t.alternate=null,t.flags|=2)}function ta(e,t,n){if(e!==null&&(t.dependencies=e.dependencies),Qa|=t.lanes,(n&t.childLanes)===0)return null;if(e!==null&&t.child!==e.child)throw Error(m(153));if(t.child!==null){for(e=t.child,n=Ta(e,e.pendingProps),t.child=n,n.return=t;e.sibling!==null;)e=e.sibling,n=n.sibling=Ta(e,e.pendingProps),n.return=t;n.sibling=null}return t.child}function Np(e,t,n){switch(t.tag){case 3:Lc(t),Sr();break;case 5:zl(t);break;case 1:Zt(t.type)&&Ms(t);break;case 4:Jo(t,t.stateNode.containerInfo);break;case 10:var a=t.type._context,r=t.memoizedProps.value;rt(Ks,a._currentValue),a._currentValue=r;break;case 13:if(a=t.memoizedState,a!==null)return a.dehydrated!==null?(rt(dt,dt.current&1),t.flags|=128,null):(n&t.child.childLanes)!==0?Nc(e,t,n):(rt(dt,dt.current&1),e=ta(e,t,n),e!==null?e.sibling:null);rt(dt,dt.current&1);break;case 19:if(a=(n&t.childLanes)!==0,(e.flags&128)!==0){if(a)return Pc(e,t,n);t.flags|=128}if(r=t.memoizedState,r!==null&&(r.rendering=null,r.tail=null,r.lastEffect=null),rt(dt,dt.current),a)break;return null;case 22:case 23:return t.lanes=0,_c(e,t,n)}return ta(e,t,n)}var Mc,wi,Dc,Oc;Mc=function(e,t){for(var n=t.child;n!==null;){if(n.tag===5||n.tag===6)e.appendChild(n.stateNode);else if(n.tag!==4&&n.child!==null){n.child.return=n,n=n.child;continue}if(n===t)break;for(;n.sibling===null;){if(n.return===null||n.return===t)return;n=n.return}n.sibling.return=n.return,n=n.sibling}},wi=function(){},Dc=function(e,t,n,a){var r=e.memoizedProps;if(r!==a){e=t.stateNode,Ua(Fn.current);var s=null;switch(n){case"input":r=Mr(e,r),a=Mr(e,a),s=[];break;case"select":r=R({},r,{value:void 0}),a=R({},a,{value:void 0}),s=[];break;case"textarea":r=Lt(e,r),a=Lt(e,a),s=[];break;default:typeof r.onClick!="function"&&typeof a.onClick=="function"&&(e.onclick=Ns)}er(n,a);var l;n=null;for(w in r)if(!a.hasOwnProperty(w)&&r.hasOwnProperty(w)&&r[w]!=null)if(w==="style"){var d=r[w];for(l in d)d.hasOwnProperty(l)&&(n||(n={}),n[l]="")}else w!=="dangerouslySetInnerHTML"&&w!=="children"&&w!=="suppressContentEditableWarning"&&w!=="suppressHydrationWarning"&&w!=="autoFocus"&&(B.hasOwnProperty(w)?s||(s=[]):(s=s||[]).push(w,null));for(w in a){var u=a[w];if(d=r!=null?r[w]:void 0,a.hasOwnProperty(w)&&u!==d&&(u!=null||d!=null))if(w==="style")if(d){for(l in d)!d.hasOwnProperty(l)||u&&u.hasOwnProperty(l)||(n||(n={}),n[l]="");for(l in u)u.hasOwnProperty(l)&&d[l]!==u[l]&&(n||(n={}),n[l]=u[l])}else n||(s||(s=[]),s.push(w,n)),n=u;else w==="dangerouslySetInnerHTML"?(u=u?u.__html:void 0,d=d?d.__html:void 0,u!=null&&d!==u&&(s=s||[]).push(w,u)):w==="children"?typeof u!="string"&&typeof u!="number"||(s=s||[]).push(w,""+u):w!=="suppressContentEditableWarning"&&w!=="suppressHydrationWarning"&&(B.hasOwnProperty(w)?(u!=null&&w==="onScroll"&&ot("scroll",e),s||d===u||(s=[])):(s=s||[]).push(w,u))}n&&(s=s||[]).push("style",n);var w=s;(t.updateQueue=w)&&(t.flags|=4)}},Oc=function(e,t,n,a){n!==a&&(t.flags|=4)};function cs(e,t){if(!ct)switch(e.tailMode){case"hidden":t=e.tail;for(var n=null;t!==null;)t.alternate!==null&&(n=t),t=t.sibling;n===null?e.tail=null:n.sibling=null;break;case"collapsed":n=e.tail;for(var a=null;n!==null;)n.alternate!==null&&(a=n),n=n.sibling;a===null?t||e.tail===null?e.tail=null:e.tail.sibling=null:a.sibling=null}}function Gt(e){var t=e.alternate!==null&&e.alternate.child===e.child,n=0,a=0;if(t)for(var r=e.child;r!==null;)n|=r.lanes|r.childLanes,a|=r.subtreeFlags&14680064,a|=r.flags&14680064,r.return=e,r=r.sibling;else for(r=e.child;r!==null;)n|=r.lanes|r.childLanes,a|=r.subtreeFlags,a|=r.flags,r.return=e,r=r.sibling;return e.subtreeFlags|=a,e.childLanes=n,t}function Rp(e,t,n){var a=t.pendingProps;switch(Ho(t),t.tag){case 2:case 16:case 15:case 0:case 11:case 7:case 8:case 12:case 9:case 14:return Gt(t),null;case 1:return Zt(t.type)&&Ps(),Gt(t),null;case 3:return a=t.stateNode,Er(),it(Jt),it(jt),ti(),a.pendingContext&&(a.context=a.pendingContext,a.pendingContext=null),(e===null||e.child===null)&&(Fs(t)?t.flags|=4:e===null||e.memoizedState.isDehydrated&&(t.flags&256)===0||(t.flags|=1024,En!==null&&(Ni(En),En=null))),wi(e,t),Gt(t),null;case 5:Zo(t);var r=Ua(rs.current);if(n=t.type,e!==null&&t.stateNode!=null)Dc(e,t,n,a,r),e.ref!==t.ref&&(t.flags|=512,t.flags|=2097152);else{if(!a){if(t.stateNode===null)throw Error(m(166));return Gt(t),null}if(e=Ua(Fn.current),Fs(t)){a=t.stateNode,n=t.type;var s=t.memoizedProps;switch(a[Bn]=t,a[Zr]=s,e=(t.mode&1)!==0,n){case"dialog":ot("cancel",a),ot("close",a);break;case"iframe":case"object":case"embed":ot("load",a);break;case"video":case"audio":for(r=0;r<$r.length;r++)ot($r[r],a);break;case"source":ot("error",a);break;case"img":case"image":case"link":ot("error",a),ot("load",a);break;case"details":ot("toggle",a);break;case"input":bs(a,s),ot("invalid",a);break;case"select":a._wrapperState={wasMultiple:!!s.multiple},ot("invalid",a);break;case"textarea":dn(a,s),ot("invalid",a)}er(n,s),r=null;for(var l in s)if(s.hasOwnProperty(l)){var d=s[l];l==="children"?typeof d=="string"?a.textContent!==d&&(s.suppressHydrationWarning!==!0&&xs(a.textContent,d,e),r=["children",d]):typeof d=="number"&&a.textContent!==""+d&&(s.suppressHydrationWarning!==!0&&xs(a.textContent,d,e),r=["children",""+d]):B.hasOwnProperty(l)&&d!=null&&l==="onScroll"&&ot("scroll",a)}switch(n){case"input":Gn(a),_a(a,s,!0);break;case"textarea":Gn(a),ye(a);break;case"select":case"option":break;default:typeof s.onClick=="function"&&(a.onclick=Ns)}a=r,t.updateQueue=a,a!==null&&(t.flags|=4)}else{l=r.nodeType===9?r:r.ownerDocument,e==="http://www.w3.org/1999/xhtml"&&(e=Za(n)),e==="http://www.w3.org/1999/xhtml"?n==="script"?(e=l.createElement("div"),e.innerHTML="<script><\/script>",e=e.removeChild(e.firstChild)):typeof a.is=="string"?e=l.createElement(n,{is:a.is}):(e=l.createElement(n),n==="select"&&(l=e,a.multiple?l.multiple=!0:a.size&&(l.size=a.size))):e=l.createElementNS(e,n),e[Bn]=t,e[Zr]=a,Mc(e,t,!1,!1),t.stateNode=e;e:{switch(l=tr(n,a),n){case"dialog":ot("cancel",e),ot("close",e),r=a;break;case"iframe":case"object":case"embed":ot("load",e),r=a;break;case"video":case"audio":for(r=0;r<$r.length;r++)ot($r[r],e);r=a;break;case"source":ot("error",e),r=a;break;case"img":case"image":case"link":ot("error",e),ot("load",e),r=a;break;case"details":ot("toggle",e),r=a;break;case"input":bs(e,a),r=Mr(e,a),ot("invalid",e);break;case"option":r=a;break;case"select":e._wrapperState={wasMultiple:!!a.multiple},r=R({},a,{value:void 0}),ot("invalid",e);break;case"textarea":dn(e,a),r=Lt(e,a),ot("invalid",e);break;default:r=a}er(n,r),d=r;for(s in d)if(d.hasOwnProperty(s)){var u=d[s];s==="style"?ws(e,u):s==="dangerouslySetInnerHTML"?(u=u?u.__html:void 0,u!=null&&Or(e,u)):s==="children"?typeof u=="string"?(n!=="textarea"||u!=="")&&Ye(e,u):typeof u=="number"&&Ye(e,""+u):s!=="suppressContentEditableWarning"&&s!=="suppressHydrationWarning"&&s!=="autoFocus"&&(B.hasOwnProperty(s)?u!=null&&s==="onScroll"&&ot("scroll",e):u!=null&&Me(e,s,u,l))}switch(n){case"input":Gn(e),_a(e,a,!1);break;case"textarea":Gn(e),ye(e);break;case"option":a.value!=null&&e.setAttribute("value",""+Pe(a.value));break;case"select":e.multiple=!!a.multiple,s=a.value,s!=null?aa(e,!!a.multiple,s,!1):a.defaultValue!=null&&aa(e,!!a.multiple,a.defaultValue,!0);break;default:typeof r.onClick=="function"&&(e.onclick=Ns)}switch(n){case"button":case"input":case"select":case"textarea":a=!!a.autoFocus;break e;case"img":a=!0;break e;default:a=!1}}a&&(t.flags|=4)}t.ref!==null&&(t.flags|=512,t.flags|=2097152)}return Gt(t),null;case 6:if(e&&t.stateNode!=null)Oc(e,t,e.memoizedProps,a);else{if(typeof a!="string"&&t.stateNode===null)throw Error(m(166));if(n=Ua(rs.current),Ua(Fn.current),Fs(t)){if(a=t.stateNode,n=t.memoizedProps,a[Bn]=t,(s=a.nodeValue!==n)&&(e=on,e!==null))switch(e.tag){case 3:xs(a.nodeValue,n,(e.mode&1)!==0);break;case 5:e.memoizedProps.suppressHydrationWarning!==!0&&xs(a.nodeValue,n,(e.mode&1)!==0)}s&&(t.flags|=4)}else a=(n.nodeType===9?n:n.ownerDocument).createTextNode(a),a[Bn]=t,t.stateNode=a}return Gt(t),null;case 13:if(it(dt),a=t.memoizedState,e===null||e.memoizedState!==null&&e.memoizedState.dehydrated!==null){if(ct&&ln!==null&&(t.mode&1)!==0&&(t.flags&128)===0)jl(),Sr(),t.flags|=98560,s=!1;else if(s=Fs(t),a!==null&&a.dehydrated!==null){if(e===null){if(!s)throw Error(m(318));if(s=t.memoizedState,s=s!==null?s.dehydrated:null,!s)throw Error(m(317));s[Bn]=t}else Sr(),(t.flags&128)===0&&(t.memoizedState=null),t.flags|=4;Gt(t),s=!1}else En!==null&&(Ni(En),En=null),s=!0;if(!s)return t.flags&65536?t:null}return(t.flags&128)!==0?(t.lanes=n,t):(a=a!==null,a!==(e!==null&&e.memoizedState!==null)&&a&&(t.child.flags|=8192,(t.mode&1)!==0&&(e===null||(dt.current&1)!==0?kt===0&&(kt=3):Mi())),t.updateQueue!==null&&(t.flags|=4),Gt(t),null);case 4:return Er(),wi(e,t),e===null&&Xr(t.stateNode.containerInfo),Gt(t),null;case 10:return Yo(t.type._context),Gt(t),null;case 17:return Zt(t.type)&&Ps(),Gt(t),null;case 19:if(it(dt),s=t.memoizedState,s===null)return Gt(t),null;if(a=(t.flags&128)!==0,l=s.rendering,l===null)if(a)cs(s,!1);else{if(kt!==0||e!==null&&(e.flags&128)!==0)for(e=t.child;e!==null;){if(l=Us(e),l!==null){for(t.flags|=128,cs(s,!1),a=l.updateQueue,a!==null&&(t.updateQueue=a,t.flags|=4),t.subtreeFlags=0,a=n,n=t.child;n!==null;)s=n,e=a,s.flags&=14680066,l=s.alternate,l===null?(s.childLanes=0,s.lanes=e,s.child=null,s.subtreeFlags=0,s.memoizedProps=null,s.memoizedState=null,s.updateQueue=null,s.dependencies=null,s.stateNode=null):(s.childLanes=l.childLanes,s.lanes=l.lanes,s.child=l.child,s.subtreeFlags=0,s.deletions=null,s.memoizedProps=l.memoizedProps,s.memoizedState=l.memoizedState,s.updateQueue=l.updateQueue,s.type=l.type,e=l.dependencies,s.dependencies=e===null?null:{lanes:e.lanes,firstContext:e.firstContext}),n=n.sibling;return rt(dt,dt.current&1|2),t.child}e=e.sibling}s.tail!==null&&p()>Lr&&(t.flags|=128,a=!0,cs(s,!1),t.lanes=4194304)}else{if(!a)if(e=Us(l),e!==null){if(t.flags|=128,a=!0,n=e.updateQueue,n!==null&&(t.updateQueue=n,t.flags|=4),cs(s,!0),s.tail===null&&s.tailMode==="hidden"&&!l.alternate&&!ct)return Gt(t),null}else 2*p()-s.renderingStartTime>Lr&&n!==1073741824&&(t.flags|=128,a=!0,cs(s,!1),t.lanes=4194304);s.isBackwards?(l.sibling=t.child,t.child=l):(n=s.last,n!==null?n.sibling=l:t.child=l,s.last=l)}return s.tail!==null?(t=s.tail,s.rendering=t,s.tail=t.sibling,s.renderingStartTime=p(),t.sibling=null,n=dt.current,rt(dt,a?n&1|2:n&1),t):(Gt(t),null);case 22:case 23:return Pi(),a=t.memoizedState!==null,e!==null&&e.memoizedState!==null!==a&&(t.flags|=8192),a&&(t.mode&1)!==0?(cn&1073741824)!==0&&(Gt(t),t.subtreeFlags&6&&(t.flags|=8192)):Gt(t),null;case 24:return null;case 25:return null}throw Error(m(156,t.tag))}function Pp(e,t){switch(Ho(t),t.tag){case 1:return Zt(t.type)&&Ps(),e=t.flags,e&65536?(t.flags=e&-65537|128,t):null;case 3:return Er(),it(Jt),it(jt),ti(),e=t.flags,(e&65536)!==0&&(e&128)===0?(t.flags=e&-65537|128,t):null;case 5:return Zo(t),null;case 13:if(it(dt),e=t.memoizedState,e!==null&&e.dehydrated!==null){if(t.alternate===null)throw Error(m(340));Sr()}return e=t.flags,e&65536?(t.flags=e&-65537|128,t):null;case 19:return it(dt),null;case 4:return Er(),null;case 10:return Yo(t.type._context),null;case 22:case 23:return Pi(),null;case 24:return null;default:return null}}var Zs=!1,Ht=!1,Mp=typeof WeakSet=="function"?WeakSet:Set,V=null;function Ar(e,t){var n=e.ref;if(n!==null)if(typeof n=="function")try{n(null)}catch(a){ut(e,t,a)}else n.current=null}function Si(e,t,n){try{n()}catch(a){ut(e,t,a)}}var Bc=!1;function Dp(e,t){if(Po=qn,e=gl(),Eo(e)){if("selectionStart"in e)var n={start:e.selectionStart,end:e.selectionEnd};else e:{n=(n=e.ownerDocument)&&n.defaultView||window;var a=n.getSelection&&n.getSelection();if(a&&a.rangeCount!==0){n=a.anchorNode;var r=a.anchorOffset,s=a.focusNode;a=a.focusOffset;try{n.nodeType,s.nodeType}catch{n=null;break e}var l=0,d=-1,u=-1,w=0,A=0,N=e,_=null;t:for(;;){for(var U;N!==n||r!==0&&N.nodeType!==3||(d=l+r),N!==s||a!==0&&N.nodeType!==3||(u=l+a),N.nodeType===3&&(l+=N.nodeValue.length),(U=N.firstChild)!==null;)_=N,N=U;for(;;){if(N===e)break t;if(_===n&&++w===r&&(d=l),_===s&&++A===a&&(u=l),(U=N.nextSibling)!==null)break;N=_,_=N.parentNode}N=U}n=d===-1||u===-1?null:{start:d,end:u}}else n=null}n=n||{start:0,end:0}}else n=null;for(Mo={focusedElem:e,selectionRange:n},qn=!1,V=t;V!==null;)if(t=V,e=t.child,(t.subtreeFlags&1028)!==0&&e!==null)e.return=t,V=e;else for(;V!==null;){t=V;try{var X=t.alternate;if((t.flags&1024)!==0)switch(t.tag){case 0:case 11:case 15:break;case 1:if(X!==null){var J=X.memoizedProps,ht=X.memoizedState,v=t.stateNode,g=v.getSnapshotBeforeUpdate(t.elementType===t.type?J:_n(t.type,J),ht);v.__reactInternalSnapshotBeforeUpdate=g}break;case 3:var b=t.stateNode.containerInfo;b.nodeType===1?b.textContent="":b.nodeType===9&&b.documentElement&&b.removeChild(b.documentElement);break;case 5:case 6:case 4:case 17:break;default:throw Error(m(163))}}catch(D){ut(t,t.return,D)}if(e=t.sibling,e!==null){e.return=t.return,V=e;break}V=t.return}return X=Bc,Bc=!1,X}function ds(e,t,n){var a=t.updateQueue;if(a=a!==null?a.lastEffect:null,a!==null){var r=a=a.next;do{if((r.tag&e)===e){var s=r.destroy;r.destroy=void 0,s!==void 0&&Si(t,n,s)}r=r.next}while(r!==a)}}function eo(e,t){if(t=t.updateQueue,t=t!==null?t.lastEffect:null,t!==null){var n=t=t.next;do{if((n.tag&e)===e){var a=n.create;n.destroy=a()}n=n.next}while(n!==t)}}function ki(e){var t=e.ref;if(t!==null){var n=e.stateNode;switch(e.tag){case 5:e=n;break;default:e=n}typeof t=="function"?t(e):t.current=e}}function Fc(e){var t=e.alternate;t!==null&&(e.alternate=null,Fc(t)),e.child=null,e.deletions=null,e.sibling=null,e.tag===5&&(t=e.stateNode,t!==null&&(delete t[Bn],delete t[Zr],delete t[Fo],delete t[fp],delete t[vp])),e.stateNode=null,e.return=null,e.dependencies=null,e.memoizedProps=null,e.memoizedState=null,e.pendingProps=null,e.stateNode=null,e.updateQueue=null}function jc(e){return e.tag===5||e.tag===3||e.tag===4}function Kc(e){e:for(;;){for(;e.sibling===null;){if(e.return===null||jc(e.return))return null;e=e.return}for(e.sibling.return=e.return,e=e.sibling;e.tag!==5&&e.tag!==6&&e.tag!==18;){if(e.flags&2||e.child===null||e.tag===4)continue e;e.child.return=e,e=e.child}if(!(e.flags&2))return e.stateNode}}function Ti(e,t,n){var a=e.tag;if(a===5||a===6)e=e.stateNode,t?n.nodeType===8?n.parentNode.insertBefore(e,t):n.insertBefore(e,t):(n.nodeType===8?(t=n.parentNode,t.insertBefore(e,n)):(t=n,t.appendChild(e)),n=n._reactRootContainer,n!=null||t.onclick!==null||(t.onclick=Ns));else if(a!==4&&(e=e.child,e!==null))for(Ti(e,t,n),e=e.sibling;e!==null;)Ti(e,t,n),e=e.sibling}function Ci(e,t,n){var a=e.tag;if(a===5||a===6)e=e.stateNode,t?n.insertBefore(e,t):n.appendChild(e);else if(a!==4&&(e=e.child,e!==null))for(Ci(e,t,n),e=e.sibling;e!==null;)Ci(e,t,n),e=e.sibling}var Nt=null,An=!1;function va(e,t,n){for(n=n.child;n!==null;)Gc(e,t,n),n=n.sibling}function Gc(e,t,n){if(pe&&typeof pe.onCommitFiberUnmount=="function")try{pe.onCommitFiberUnmount(H,n)}catch{}switch(n.tag){case 5:Ht||Ar(n,t);case 6:var a=Nt,r=An;Nt=null,va(e,t,n),Nt=a,An=r,Nt!==null&&(An?(e=Nt,n=n.stateNode,e.nodeType===8?e.parentNode.removeChild(n):e.removeChild(n)):Nt.removeChild(n.stateNode));break;case 18:Nt!==null&&(An?(e=Nt,n=n.stateNode,e.nodeType===8?Bo(e.parentNode,n):e.nodeType===1&&Bo(e,n),Sn(e)):Bo(Nt,n.stateNode));break;case 4:a=Nt,r=An,Nt=n.stateNode.containerInfo,An=!0,va(e,t,n),Nt=a,An=r;break;case 0:case 11:case 14:case 15:if(!Ht&&(a=n.updateQueue,a!==null&&(a=a.lastEffect,a!==null))){r=a=a.next;do{var s=r,l=s.destroy;s=s.tag,l!==void 0&&((s&2)!==0||(s&4)!==0)&&Si(n,t,l),r=r.next}while(r!==a)}va(e,t,n);break;case 1:if(!Ht&&(Ar(n,t),a=n.stateNode,typeof a.componentWillUnmount=="function"))try{a.props=n.memoizedProps,a.state=n.memoizedState,a.componentWillUnmount()}catch(d){ut(n,t,d)}va(e,t,n);break;case 21:va(e,t,n);break;case 22:n.mode&1?(Ht=(a=Ht)||n.memoizedState!==null,va(e,t,n),Ht=a):va(e,t,n);break;default:va(e,t,n)}}function Hc(e){var t=e.updateQueue;if(t!==null){e.updateQueue=null;var n=e.stateNode;n===null&&(n=e.stateNode=new Mp),t.forEach(function(a){var r=Up.bind(null,e,a);n.has(a)||(n.add(a),a.then(r,r))})}}function In(e,t){var n=t.deletions;if(n!==null)for(var a=0;a<n.length;a++){var r=n[a];try{var s=e,l=t,d=l;e:for(;d!==null;){switch(d.tag){case 5:Nt=d.stateNode,An=!1;break e;case 3:Nt=d.stateNode.containerInfo,An=!0;break e;case 4:Nt=d.stateNode.containerInfo,An=!0;break e}d=d.return}if(Nt===null)throw Error(m(160));Gc(s,l,r),Nt=null,An=!1;var u=r.alternate;u!==null&&(u.return=null),r.return=null}catch(w){ut(r,t,w)}}if(t.subtreeFlags&12854)for(t=t.child;t!==null;)Wc(t,e),t=t.sibling}function Wc(e,t){var n=e.alternate,a=e.flags;switch(e.tag){case 0:case 11:case 14:case 15:if(In(t,e),Kn(e),a&4){try{ds(3,e,e.return),eo(3,e)}catch(J){ut(e,e.return,J)}try{ds(5,e,e.return)}catch(J){ut(e,e.return,J)}}break;case 1:In(t,e),Kn(e),a&512&&n!==null&&Ar(n,n.return);break;case 5:if(In(t,e),Kn(e),a&512&&n!==null&&Ar(n,n.return),e.flags&32){var r=e.stateNode;try{Ye(r,"")}catch(J){ut(e,e.return,J)}}if(a&4&&(r=e.stateNode,r!=null)){var s=e.memoizedProps,l=n!==null?n.memoizedProps:s,d=e.type,u=e.updateQueue;if(e.updateQueue=null,u!==null)try{d==="input"&&s.type==="radio"&&s.name!=null&&Ja(r,s),tr(d,l);var w=tr(d,s);for(l=0;l<u.length;l+=2){var A=u[l],N=u[l+1];A==="style"?ws(r,N):A==="dangerouslySetInnerHTML"?Or(r,N):A==="children"?Ye(r,N):Me(r,A,N,w)}switch(d){case"input":Ea(r,s);break;case"textarea":vn(r,s);break;case"select":var _=r._wrapperState.wasMultiple;r._wrapperState.wasMultiple=!!s.multiple;var U=s.value;U!=null?aa(r,!!s.multiple,U,!1):_!==!!s.multiple&&(s.defaultValue!=null?aa(r,!!s.multiple,s.defaultValue,!0):aa(r,!!s.multiple,s.multiple?[]:"",!1))}r[Zr]=s}catch(J){ut(e,e.return,J)}}break;case 6:if(In(t,e),Kn(e),a&4){if(e.stateNode===null)throw Error(m(162));r=e.stateNode,s=e.memoizedProps;try{r.nodeValue=s}catch(J){ut(e,e.return,J)}}break;case 3:if(In(t,e),Kn(e),a&4&&n!==null&&n.memoizedState.isDehydrated)try{Sn(t.containerInfo)}catch(J){ut(e,e.return,J)}break;case 4:In(t,e),Kn(e);break;case 13:In(t,e),Kn(e),r=e.child,r.flags&8192&&(s=r.memoizedState!==null,r.stateNode.isHidden=s,!s||r.alternate!==null&&r.alternate.memoizedState!==null||(Ai=p())),a&4&&Hc(e);break;case 22:if(A=n!==null&&n.memoizedState!==null,e.mode&1?(Ht=(w=Ht)||A,In(t,e),Ht=w):In(t,e),Kn(e),a&8192){if(w=e.memoizedState!==null,(e.stateNode.isHidden=w)&&!A&&(e.mode&1)!==0)for(V=e,A=e.child;A!==null;){for(N=V=A;V!==null;){switch(_=V,U=_.child,_.tag){case 0:case 11:case 14:case 15:ds(4,_,_.return);break;case 1:Ar(_,_.return);var X=_.stateNode;if(typeof X.componentWillUnmount=="function"){a=_,n=_.return;try{t=a,X.props=t.memoizedProps,X.state=t.memoizedState,X.componentWillUnmount()}catch(J){ut(a,n,J)}}break;case 5:Ar(_,_.return);break;case 22:if(_.memoizedState!==null){Qc(N);continue}}U!==null?(U.return=_,V=U):Qc(N)}A=A.sibling}e:for(A=null,N=e;;){if(N.tag===5){if(A===null){A=N;try{r=N.stateNode,w?(s=r.style,typeof s.setProperty=="function"?s.setProperty("display","none","important"):s.display="none"):(d=N.stateNode,u=N.memoizedProps.style,l=u!=null&&u.hasOwnProperty("display")?u.display:null,d.style.display=Br("display",l))}catch(J){ut(e,e.return,J)}}}else if(N.tag===6){if(A===null)try{N.stateNode.nodeValue=w?"":N.memoizedProps}catch(J){ut(e,e.return,J)}}else if((N.tag!==22&&N.tag!==23||N.memoizedState===null||N===e)&&N.child!==null){N.child.return=N,N=N.child;continue}if(N===e)break e;for(;N.sibling===null;){if(N.return===null||N.return===e)break e;A===N&&(A=null),N=N.return}A===N&&(A=null),N.sibling.return=N.return,N=N.sibling}}break;case 19:In(t,e),Kn(e),a&4&&Hc(e);break;case 21:break;default:In(t,e),Kn(e)}}function Kn(e){var t=e.flags;if(t&2){try{e:{for(var n=e.return;n!==null;){if(jc(n)){var a=n;break e}n=n.return}throw Error(m(160))}switch(a.tag){case 5:var r=a.stateNode;a.flags&32&&(Ye(r,""),a.flags&=-33);var s=Kc(e);Ci(e,s,r);break;case 3:case 4:var l=a.stateNode.containerInfo,d=Kc(e);Ti(e,d,l);break;default:throw Error(m(161))}}catch(u){ut(e,e.return,u)}e.flags&=-3}t&4096&&(e.flags&=-4097)}function Op(e,t,n){V=e,Uc(e)}function Uc(e,t,n){for(var a=(e.mode&1)!==0;V!==null;){var r=V,s=r.child;if(r.tag===22&&a){var l=r.memoizedState!==null||Zs;if(!l){var d=r.alternate,u=d!==null&&d.memoizedState!==null||Ht;d=Zs;var w=Ht;if(Zs=l,(Ht=u)&&!w)for(V=r;V!==null;)l=V,u=l.child,l.tag===22&&l.memoizedState!==null?zc(r):u!==null?(u.return=l,V=u):zc(r);for(;s!==null;)V=s,Uc(s),s=s.sibling;V=r,Zs=d,Ht=w}qc(e)}else(r.subtreeFlags&8772)!==0&&s!==null?(s.return=r,V=s):qc(e)}}function qc(e){for(;V!==null;){var t=V;if((t.flags&8772)!==0){var n=t.alternate;try{if((t.flags&8772)!==0)switch(t.tag){case 0:case 11:case 15:Ht||eo(5,t);break;case 1:var a=t.stateNode;if(t.flags&4&&!Ht)if(n===null)a.componentDidMount();else{var r=t.elementType===t.type?n.memoizedProps:_n(t.type,n.memoizedProps);a.componentDidUpdate(r,n.memoizedState,a.__reactInternalSnapshotBeforeUpdate)}var s=t.updateQueue;s!==null&&Ql(t,s,a);break;case 3:var l=t.updateQueue;if(l!==null){if(n=null,t.child!==null)switch(t.child.tag){case 5:n=t.child.stateNode;break;case 1:n=t.child.stateNode}Ql(t,l,n)}break;case 5:var d=t.stateNode;if(n===null&&t.flags&4){n=d;var u=t.memoizedProps;switch(t.type){case"button":case"input":case"select":case"textarea":u.autoFocus&&n.focus();break;case"img":u.src&&(n.src=u.src)}}break;case 6:break;case 4:break;case 12:break;case 13:if(t.memoizedState===null){var w=t.alternate;if(w!==null){var A=w.memoizedState;if(A!==null){var N=A.dehydrated;N!==null&&Sn(N)}}}break;case 19:case 17:case 21:case 22:case 23:case 25:break;default:throw Error(m(163))}Ht||t.flags&512&&ki(t)}catch(_){ut(t,t.return,_)}}if(t===e){V=null;break}if(n=t.sibling,n!==null){n.return=t.return,V=n;break}V=t.return}}function Qc(e){for(;V!==null;){var t=V;if(t===e){V=null;break}var n=t.sibling;if(n!==null){n.return=t.return,V=n;break}V=t.return}}function zc(e){for(;V!==null;){var t=V;try{switch(t.tag){case 0:case 11:case 15:var n=t.return;try{eo(4,t)}catch(u){ut(t,n,u)}break;case 1:var a=t.stateNode;if(typeof a.componentDidMount=="function"){var r=t.return;try{a.componentDidMount()}catch(u){ut(t,r,u)}}var s=t.return;try{ki(t)}catch(u){ut(t,s,u)}break;case 5:var l=t.return;try{ki(t)}catch(u){ut(t,l,u)}}}catch(u){ut(t,t.return,u)}if(t===e){V=null;break}var d=t.sibling;if(d!==null){d.return=t.return,V=d;break}V=t.return}}var Bp=Math.ceil,to=F.ReactCurrentDispatcher,Ei=F.ReactCurrentOwner,yn=F.ReactCurrentBatchConfig,Ke=0,At=null,bt=null,Rt=0,cn=0,Ir=ma(0),kt=0,ps=null,Qa=0,no=0,_i=0,us=null,tn=null,Ai=0,Lr=1/0,na=null,ao=!1,Ii=null,ba=null,ro=!1,wa=null,so=0,ms=0,Li=null,oo=-1,io=0;function $t(){return(Ke&6)!==0?p():oo!==-1?oo:oo=p()}function Sa(e){return(e.mode&1)===0?1:(Ke&2)!==0&&Rt!==0?Rt&-Rt:wp.transition!==null?(io===0&&(io=qe()),io):(e=be,e!==0||(e=window.event,e=e===void 0?16:Ts(e.type)),e)}function Ln(e,t,n,a){if(50<ms)throw ms=0,Li=null,Error(m(185));Je(e,n,a),((Ke&2)===0||e!==At)&&(e===At&&((Ke&2)===0&&(no|=n),kt===4&&ka(e,Rt)),nn(e,a),n===1&&Ke===0&&(t.mode&1)===0&&(Lr=p()+500,Ds&&ga()))}function nn(e,t){var n=e.callbackNode;tt(e,t);var a=re(e,e===At?Rt:0);if(a===0)n!==null&&k(n),e.callbackNode=null,e.callbackPriority=0;else if(t=a&-a,e.callbackPriority!==t){if(n!=null&&k(n),t===1)e.tag===0?bp(Vc.bind(null,e)):Ml(Vc.bind(null,e)),gp(function(){(Ke&6)===0&&ga()}),n=null;else{switch(Ve(a)){case 1:n=M;break;case 4:n=W;break;case 16:n=K;break;case 536870912:n=G;break;default:n=K}n=ad(n,Yc.bind(null,e))}e.callbackPriority=t,e.callbackNode=n}}function Yc(e,t){if(oo=-1,io=0,(Ke&6)!==0)throw Error(m(327));var n=e.callbackNode;if(xr()&&e.callbackNode!==n)return null;var a=re(e,e===At?Rt:0);if(a===0)return null;if((a&30)!==0||(a&e.expiredLanes)!==0||t)t=lo(e,a);else{t=a;var r=Ke;Ke|=2;var s=Xc();(At!==e||Rt!==t)&&(na=null,Lr=p()+500,Ya(e,t));do try{Kp();break}catch(d){$c(e,d)}while(!0);zo(),to.current=s,Ke=r,bt!==null?t=0:(At=null,Rt=0,t=kt)}if(t!==0){if(t===2&&(r=nt(e),r!==0&&(a=r,t=xi(e,r))),t===1)throw n=ps,Ya(e,0),ka(e,a),nn(e,p()),n;if(t===6)ka(e,a);else{if(r=e.current.alternate,(a&30)===0&&!Fp(r)&&(t=lo(e,a),t===2&&(s=nt(e),s!==0&&(a=s,t=xi(e,s))),t===1))throw n=ps,Ya(e,0),ka(e,a),nn(e,p()),n;switch(e.finishedWork=r,e.finishedLanes=a,t){case 0:case 1:throw Error(m(345));case 2:Va(e,tn,na);break;case 3:if(ka(e,a),(a&130023424)===a&&(t=Ai+500-p(),10<t)){if(re(e,0)!==0)break;if(r=e.suspendedLanes,(r&a)!==a){$t(),e.pingedLanes|=e.suspendedLanes&r;break}e.timeoutHandle=Oo(Va.bind(null,e,tn,na),t);break}Va(e,tn,na);break;case 4:if(ka(e,a),(a&4194240)===a)break;for(t=e.eventTimes,r=-1;0<a;){var l=31-fe(a);s=1<<l,l=t[l],l>r&&(r=l),a&=~s}if(a=r,a=p()-a,a=(120>a?120:480>a?480:1080>a?1080:1920>a?1920:3e3>a?3e3:4320>a?4320:1960*Bp(a/1960))-a,10<a){e.timeoutHandle=Oo(Va.bind(null,e,tn,na),a);break}Va(e,tn,na);break;case 5:Va(e,tn,na);break;default:throw Error(m(329))}}}return nn(e,p()),e.callbackNode===n?Yc.bind(null,e):null}function xi(e,t){var n=us;return e.current.memoizedState.isDehydrated&&(Ya(e,t).flags|=256),e=lo(e,t),e!==2&&(t=tn,tn=n,t!==null&&Ni(t)),e}function Ni(e){tn===null?tn=e:tn.push.apply(tn,e)}function Fp(e){for(var t=e;;){if(t.flags&16384){var n=t.updateQueue;if(n!==null&&(n=n.stores,n!==null))for(var a=0;a<n.length;a++){var r=n[a],s=r.getSnapshot;r=r.value;try{if(!Cn(s(),r))return!1}catch{return!1}}}if(n=t.child,t.subtreeFlags&16384&&n!==null)n.return=t,t=n;else{if(t===e)break;for(;t.sibling===null;){if(t.return===null||t.return===e)return!0;t=t.return}t.sibling.return=t.return,t=t.sibling}}return!0}function ka(e,t){for(t&=~_i,t&=~no,e.suspendedLanes|=t,e.pingedLanes&=~t,e=e.expirationTimes;0<t;){var n=31-fe(t),a=1<<n;e[n]=-1,t&=~a}}function Vc(e){if((Ke&6)!==0)throw Error(m(327));xr();var t=re(e,0);if((t&1)===0)return nn(e,p()),null;var n=lo(e,t);if(e.tag!==0&&n===2){var a=nt(e);a!==0&&(t=a,n=xi(e,a))}if(n===1)throw n=ps,Ya(e,0),ka(e,t),nn(e,p()),n;if(n===6)throw Error(m(345));return e.finishedWork=e.current.alternate,e.finishedLanes=t,Va(e,tn,na),nn(e,p()),null}function Ri(e,t){var n=Ke;Ke|=1;try{return e(t)}finally{Ke=n,Ke===0&&(Lr=p()+500,Ds&&ga())}}function za(e){wa!==null&&wa.tag===0&&(Ke&6)===0&&xr();var t=Ke;Ke|=1;var n=yn.transition,a=be;try{if(yn.transition=null,be=1,e)return e()}finally{be=a,yn.transition=n,Ke=t,(Ke&6)===0&&ga()}}function Pi(){cn=Ir.current,it(Ir)}function Ya(e,t){e.finishedWork=null,e.finishedLanes=0;var n=e.timeoutHandle;if(n!==-1&&(e.timeoutHandle=-1,hp(n)),bt!==null)for(n=bt.return;n!==null;){var a=n;switch(Ho(a),a.tag){case 1:a=a.type.childContextTypes,a!=null&&Ps();break;case 3:Er(),it(Jt),it(jt),ti();break;case 5:Zo(a);break;case 4:Er();break;case 13:it(dt);break;case 19:it(dt);break;case 10:Yo(a.type._context);break;case 22:case 23:Pi()}n=n.return}if(At=e,bt=e=Ta(e.current,null),Rt=cn=t,kt=0,ps=null,_i=no=Qa=0,tn=us=null,Wa!==null){for(t=0;t<Wa.length;t++)if(n=Wa[t],a=n.interleaved,a!==null){n.interleaved=null;var r=a.next,s=n.pending;if(s!==null){var l=s.next;s.next=r,a.next=l}n.pending=a}Wa=null}return e}function $c(e,t){do{var n=bt;try{if(zo(),qs.current=Vs,Qs){for(var a=pt.memoizedState;a!==null;){var r=a.queue;r!==null&&(r.pending=null),a=a.next}Qs=!1}if(qa=0,_t=St=pt=null,ss=!1,os=0,Ei.current=null,n===null||n.return===null){kt=1,ps=t,bt=null;break}e:{var s=e,l=n.return,d=n,u=t;if(t=Rt,d.flags|=32768,u!==null&&typeof u=="object"&&typeof u.then=="function"){var w=u,A=d,N=A.tag;if((A.mode&1)===0&&(N===0||N===11||N===15)){var _=A.alternate;_?(A.updateQueue=_.updateQueue,A.memoizedState=_.memoizedState,A.lanes=_.lanes):(A.updateQueue=null,A.memoizedState=null)}var U=Sc(l);if(U!==null){U.flags&=-257,kc(U,l,d,s,t),U.mode&1&&wc(s,w,t),t=U,u=w;var X=t.updateQueue;if(X===null){var J=new Set;J.add(u),t.updateQueue=J}else X.add(u);break e}else{if((t&1)===0){wc(s,w,t),Mi();break e}u=Error(m(426))}}else if(ct&&d.mode&1){var ht=Sc(l);if(ht!==null){(ht.flags&65536)===0&&(ht.flags|=256),kc(ht,l,d,s,t),qo(_r(u,d));break e}}s=u=_r(u,d),kt!==4&&(kt=2),us===null?us=[s]:us.push(s),s=l;do{switch(s.tag){case 3:s.flags|=65536,t&=-t,s.lanes|=t;var v=vc(s,u,t);ql(s,v);break e;case 1:d=u;var g=s.type,b=s.stateNode;if((s.flags&128)===0&&(typeof g.getDerivedStateFromError=="function"||b!==null&&typeof b.componentDidCatch=="function"&&(ba===null||!ba.has(b)))){s.flags|=65536,t&=-t,s.lanes|=t;var D=bc(s,d,t);ql(s,D);break e}}s=s.return}while(s!==null)}Zc(n)}catch(ne){t=ne,bt===n&&n!==null&&(bt=n=n.return);continue}break}while(!0)}function Xc(){var e=to.current;return to.current=Vs,e===null?Vs:e}function Mi(){(kt===0||kt===3||kt===2)&&(kt=4),At===null||(Qa&268435455)===0&&(no&268435455)===0||ka(At,Rt)}function lo(e,t){var n=Ke;Ke|=2;var a=Xc();(At!==e||Rt!==t)&&(na=null,Ya(e,t));do try{jp();break}catch(r){$c(e,r)}while(!0);if(zo(),Ke=n,to.current=a,bt!==null)throw Error(m(261));return At=null,Rt=0,kt}function jp(){for(;bt!==null;)Jc(bt)}function Kp(){for(;bt!==null&&!C();)Jc(bt)}function Jc(e){var t=nd(e.alternate,e,cn);e.memoizedProps=e.pendingProps,t===null?Zc(e):bt=t,Ei.current=null}function Zc(e){var t=e;do{var n=t.alternate;if(e=t.return,(t.flags&32768)===0){if(n=Rp(n,t,cn),n!==null){bt=n;return}}else{if(n=Pp(n,t),n!==null){n.flags&=32767,bt=n;return}if(e!==null)e.flags|=32768,e.subtreeFlags=0,e.deletions=null;else{kt=6,bt=null;return}}if(t=t.sibling,t!==null){bt=t;return}bt=t=e}while(t!==null);kt===0&&(kt=5)}function Va(e,t,n){var a=be,r=yn.transition;try{yn.transition=null,be=1,Gp(e,t,n,a)}finally{yn.transition=r,be=a}return null}function Gp(e,t,n,a){do xr();while(wa!==null);if((Ke&6)!==0)throw Error(m(327));n=e.finishedWork;var r=e.finishedLanes;if(n===null)return null;if(e.finishedWork=null,e.finishedLanes=0,n===e.current)throw Error(m(177));e.callbackNode=null,e.callbackPriority=0;var s=n.lanes|n.childLanes;if(at(e,s),e===At&&(bt=At=null,Rt=0),(n.subtreeFlags&2064)===0&&(n.flags&2064)===0||ro||(ro=!0,ad(K,function(){return xr(),null})),s=(n.flags&15990)!==0,(n.subtreeFlags&15990)!==0||s){s=yn.transition,yn.transition=null;var l=be;be=1;var d=Ke;Ke|=4,Ei.current=null,Dp(e,n),Wc(n,e),ip(Mo),qn=!!Po,Mo=Po=null,e.current=n,Op(n),E(),Ke=d,be=l,yn.transition=s}else e.current=n;if(ro&&(ro=!1,wa=e,so=r),s=e.pendingLanes,s===0&&(ba=null),Fe(n.stateNode),nn(e,p()),t!==null)for(a=e.onRecoverableError,n=0;n<t.length;n++)r=t[n],a(r.value,{componentStack:r.stack,digest:r.digest});if(ao)throw ao=!1,e=Ii,Ii=null,e;return(so&1)!==0&&e.tag!==0&&xr(),s=e.pendingLanes,(s&1)!==0?e===Li?ms++:(ms=0,Li=e):ms=0,ga(),null}function xr(){if(wa!==null){var e=Ve(so),t=yn.transition,n=be;try{if(yn.transition=null,be=16>e?16:e,wa===null)var a=!1;else{if(e=wa,wa=null,so=0,(Ke&6)!==0)throw Error(m(331));var r=Ke;for(Ke|=4,V=e.current;V!==null;){var s=V,l=s.child;if((V.flags&16)!==0){var d=s.deletions;if(d!==null){for(var u=0;u<d.length;u++){var w=d[u];for(V=w;V!==null;){var A=V;switch(A.tag){case 0:case 11:case 15:ds(8,A,s)}var N=A.child;if(N!==null)N.return=A,V=N;else for(;V!==null;){A=V;var _=A.sibling,U=A.return;if(Fc(A),A===w){V=null;break}if(_!==null){_.return=U,V=_;break}V=U}}}var X=s.alternate;if(X!==null){var J=X.child;if(J!==null){X.child=null;do{var ht=J.sibling;J.sibling=null,J=ht}while(J!==null)}}V=s}}if((s.subtreeFlags&2064)!==0&&l!==null)l.return=s,V=l;else e:for(;V!==null;){if(s=V,(s.flags&2048)!==0)switch(s.tag){case 0:case 11:case 15:ds(9,s,s.return)}var v=s.sibling;if(v!==null){v.return=s.return,V=v;break e}V=s.return}}var g=e.current;for(V=g;V!==null;){l=V;var b=l.child;if((l.subtreeFlags&2064)!==0&&b!==null)b.return=l,V=b;else e:for(l=g;V!==null;){if(d=V,(d.flags&2048)!==0)try{switch(d.tag){case 0:case 11:case 15:eo(9,d)}}catch(ne){ut(d,d.return,ne)}if(d===l){V=null;break e}var D=d.sibling;if(D!==null){D.return=d.return,V=D;break e}V=d.return}}if(Ke=r,ga(),pe&&typeof pe.onPostCommitFiberRoot=="function")try{pe.onPostCommitFiberRoot(H,e)}catch{}a=!0}return a}finally{be=n,yn.transition=t}}return!1}function ed(e,t,n){t=_r(n,t),t=vc(e,t,1),e=fa(e,t,1),t=$t(),e!==null&&(Je(e,1,t),nn(e,t))}function ut(e,t,n){if(e.tag===3)ed(e,e,n);else for(;t!==null;){if(t.tag===3){ed(t,e,n);break}else if(t.tag===1){var a=t.stateNode;if(typeof t.type.getDerivedStateFromError=="function"||typeof a.componentDidCatch=="function"&&(ba===null||!ba.has(a))){e=_r(n,e),e=bc(t,e,1),t=fa(t,e,1),e=$t(),t!==null&&(Je(t,1,e),nn(t,e));break}}t=t.return}}function Hp(e,t,n){var a=e.pingCache;a!==null&&a.delete(t),t=$t(),e.pingedLanes|=e.suspendedLanes&n,At===e&&(Rt&n)===n&&(kt===4||kt===3&&(Rt&130023424)===Rt&&500>p()-Ai?Ya(e,0):_i|=n),nn(e,t)}function td(e,t){t===0&&((e.mode&1)===0?t=1:(t=me,me<<=1,(me&130023424)===0&&(me=4194304)));var n=$t();e=Zn(e,t),e!==null&&(Je(e,t,n),nn(e,n))}function Wp(e){var t=e.memoizedState,n=0;t!==null&&(n=t.retryLane),td(e,n)}function Up(e,t){var n=0;switch(e.tag){case 13:var a=e.stateNode,r=e.memoizedState;r!==null&&(n=r.retryLane);break;case 19:a=e.stateNode;break;default:throw Error(m(314))}a!==null&&a.delete(t),td(e,n)}var nd;nd=function(e,t,n){if(e!==null)if(e.memoizedProps!==t.pendingProps||Jt.current)en=!0;else{if((e.lanes&n)===0&&(t.flags&128)===0)return en=!1,Np(e,t,n);en=(e.flags&131072)!==0}else en=!1,ct&&(t.flags&1048576)!==0&&Dl(t,Bs,t.index);switch(t.lanes=0,t.tag){case 2:var a=t.type;Js(e,t),e=t.pendingProps;var r=vr(t,jt.current);Cr(t,n),r=ri(null,t,a,e,r,n);var s=si();return t.flags|=1,typeof r=="object"&&r!==null&&typeof r.render=="function"&&r.$$typeof===void 0?(t.tag=1,t.memoizedState=null,t.updateQueue=null,Zt(a)?(s=!0,Ms(t)):s=!1,t.memoizedState=r.state!==null&&r.state!==void 0?r.state:null,Xo(t),r.updater=$s,t.stateNode=r,r._reactInternals=t,pi(t,a,e,n),t=gi(null,t,a,!0,s,n)):(t.tag=0,ct&&s&&Go(t),Vt(null,t,r,n),t=t.child),t;case 16:a=t.elementType;e:{switch(Js(e,t),e=t.pendingProps,r=a._init,a=r(a._payload),t.type=a,r=t.tag=Qp(a),e=_n(a,e),r){case 0:t=hi(null,t,a,e,n);break e;case 1:t=Ic(null,t,a,e,n);break e;case 11:t=Tc(null,t,a,e,n);break e;case 14:t=Cc(null,t,a,_n(a.type,e),n);break e}throw Error(m(306,a,""))}return t;case 0:return a=t.type,r=t.pendingProps,r=t.elementType===a?r:_n(a,r),hi(e,t,a,r,n);case 1:return a=t.type,r=t.pendingProps,r=t.elementType===a?r:_n(a,r),Ic(e,t,a,r,n);case 3:e:{if(Lc(t),e===null)throw Error(m(387));a=t.pendingProps,s=t.memoizedState,r=s.element,Ul(e,t),Ws(t,a,null,n);var l=t.memoizedState;if(a=l.element,s.isDehydrated)if(s={element:a,isDehydrated:!1,cache:l.cache,pendingSuspenseBoundaries:l.pendingSuspenseBoundaries,transitions:l.transitions},t.updateQueue.baseState=s,t.memoizedState=s,t.flags&256){r=_r(Error(m(423)),t),t=xc(e,t,a,n,r);break e}else if(a!==r){r=_r(Error(m(424)),t),t=xc(e,t,a,n,r);break e}else for(ln=ua(t.stateNode.containerInfo.firstChild),on=t,ct=!0,En=null,n=Hl(t,null,a,n),t.child=n;n;)n.flags=n.flags&-3|4096,n=n.sibling;else{if(Sr(),a===r){t=ta(e,t,n);break e}Vt(e,t,a,n)}t=t.child}return t;case 5:return zl(t),e===null&&Uo(t),a=t.type,r=t.pendingProps,s=e!==null?e.memoizedProps:null,l=r.children,Do(a,r)?l=null:s!==null&&Do(a,s)&&(t.flags|=32),Ac(e,t),Vt(e,t,l,n),t.child;case 6:return e===null&&Uo(t),null;case 13:return Nc(e,t,n);case 4:return Jo(t,t.stateNode.containerInfo),a=t.pendingProps,e===null?t.child=kr(t,null,a,n):Vt(e,t,a,n),t.child;case 11:return a=t.type,r=t.pendingProps,r=t.elementType===a?r:_n(a,r),Tc(e,t,a,r,n);case 7:return Vt(e,t,t.pendingProps,n),t.child;case 8:return Vt(e,t,t.pendingProps.children,n),t.child;case 12:return Vt(e,t,t.pendingProps.children,n),t.child;case 10:e:{if(a=t.type._context,r=t.pendingProps,s=t.memoizedProps,l=r.value,rt(Ks,a._currentValue),a._currentValue=l,s!==null)if(Cn(s.value,l)){if(s.children===r.children&&!Jt.current){t=ta(e,t,n);break e}}else for(s=t.child,s!==null&&(s.return=t);s!==null;){var d=s.dependencies;if(d!==null){l=s.child;for(var u=d.firstContext;u!==null;){if(u.context===a){if(s.tag===1){u=ea(-1,n&-n),u.tag=2;var w=s.updateQueue;if(w!==null){w=w.shared;var A=w.pending;A===null?u.next=u:(u.next=A.next,A.next=u),w.pending=u}}s.lanes|=n,u=s.alternate,u!==null&&(u.lanes|=n),Vo(s.return,n,t),d.lanes|=n;break}u=u.next}}else if(s.tag===10)l=s.type===t.type?null:s.child;else if(s.tag===18){if(l=s.return,l===null)throw Error(m(341));l.lanes|=n,d=l.alternate,d!==null&&(d.lanes|=n),Vo(l,n,t),l=s.sibling}else l=s.child;if(l!==null)l.return=s;else for(l=s;l!==null;){if(l===t){l=null;break}if(s=l.sibling,s!==null){s.return=l.return,l=s;break}l=l.return}s=l}Vt(e,t,r.children,n),t=t.child}return t;case 9:return r=t.type,a=t.pendingProps.children,Cr(t,n),r=hn(r),a=a(r),t.flags|=1,Vt(e,t,a,n),t.child;case 14:return a=t.type,r=_n(a,t.pendingProps),r=_n(a.type,r),Cc(e,t,a,r,n);case 15:return Ec(e,t,t.type,t.pendingProps,n);case 17:return a=t.type,r=t.pendingProps,r=t.elementType===a?r:_n(a,r),Js(e,t),t.tag=1,Zt(a)?(e=!0,Ms(t)):e=!1,Cr(t,n),yc(t,a,r),pi(t,a,r,n),gi(null,t,a,!0,e,n);case 19:return Pc(e,t,n);case 22:return _c(e,t,n)}throw Error(m(156,t.tag))};function ad(e,t){return f(e,t)}function qp(e,t,n,a){this.tag=e,this.key=n,this.sibling=this.child=this.return=this.stateNode=this.type=this.elementType=null,this.index=0,this.ref=null,this.pendingProps=t,this.dependencies=this.memoizedState=this.updateQueue=this.memoizedProps=null,this.mode=a,this.subtreeFlags=this.flags=0,this.deletions=null,this.childLanes=this.lanes=0,this.alternate=null}function fn(e,t,n,a){return new qp(e,t,n,a)}function Di(e){return e=e.prototype,!(!e||!e.isReactComponent)}function Qp(e){if(typeof e=="function")return Di(e)?1:0;if(e!=null){if(e=e.$$typeof,e===st)return 11;if(e===ke)return 14}return 2}function Ta(e,t){var n=e.alternate;return n===null?(n=fn(e.tag,t,e.key,e.mode),n.elementType=e.elementType,n.type=e.type,n.stateNode=e.stateNode,n.alternate=e,e.alternate=n):(n.pendingProps=t,n.type=e.type,n.flags=0,n.subtreeFlags=0,n.deletions=null),n.flags=e.flags&14680064,n.childLanes=e.childLanes,n.lanes=e.lanes,n.child=e.child,n.memoizedProps=e.memoizedProps,n.memoizedState=e.memoizedState,n.updateQueue=e.updateQueue,t=e.dependencies,n.dependencies=t===null?null:{lanes:t.lanes,firstContext:t.firstContext},n.sibling=e.sibling,n.index=e.index,n.ref=e.ref,n}function co(e,t,n,a,r,s){var l=2;if(a=e,typeof e=="function")Di(e)&&(l=1);else if(typeof e=="string")l=5;else e:switch(e){case ce:return $a(n.children,r,s,t);case xe:l=8,r|=8;break;case Ee:return e=fn(12,n,t,r|2),e.elementType=Ee,e.lanes=s,e;case te:return e=fn(13,n,t,r),e.elementType=te,e.lanes=s,e;case x:return e=fn(19,n,t,r),e.elementType=x,e.lanes=s,e;case Be:return po(n,r,s,t);default:if(typeof e=="object"&&e!==null)switch(e.$$typeof){case Ne:l=10;break e;case Ge:l=9;break e;case st:l=11;break e;case ke:l=14;break e;case Oe:l=16,a=null;break e}throw Error(m(130,e==null?e:typeof e,""))}return t=fn(l,n,t,r),t.elementType=e,t.type=a,t.lanes=s,t}function $a(e,t,n,a){return e=fn(7,e,a,t),e.lanes=n,e}function po(e,t,n,a){return e=fn(22,e,a,t),e.elementType=Be,e.lanes=n,e.stateNode={isHidden:!1},e}function Oi(e,t,n){return e=fn(6,e,null,t),e.lanes=n,e}function Bi(e,t,n){return t=fn(4,e.children!==null?e.children:[],e.key,t),t.lanes=n,t.stateNode={containerInfo:e.containerInfo,pendingChildren:null,implementation:e.implementation},t}function zp(e,t,n,a,r){this.tag=t,this.containerInfo=e,this.finishedWork=this.pingCache=this.current=this.pendingChildren=null,this.timeoutHandle=-1,this.callbackNode=this.pendingContext=this.context=null,this.callbackPriority=0,this.eventTimes=Qe(0),this.expirationTimes=Qe(-1),this.entangledLanes=this.finishedLanes=this.mutableReadLanes=this.expiredLanes=this.pingedLanes=this.suspendedLanes=this.pendingLanes=0,this.entanglements=Qe(0),this.identifierPrefix=a,this.onRecoverableError=r,this.mutableSourceEagerHydrationData=null}function Fi(e,t,n,a,r,s,l,d,u){return e=new zp(e,t,n,d,u),t===1?(t=1,s===!0&&(t|=8)):t=0,s=fn(3,null,null,t),e.current=s,s.stateNode=e,s.memoizedState={element:a,isDehydrated:n,cache:null,transitions:null,pendingSuspenseBoundaries:null},Xo(s),e}function Yp(e,t,n){var a=3<arguments.length&&arguments[3]!==void 0?arguments[3]:null;return{$$typeof:le,key:a==null?null:""+a,children:e,containerInfo:t,implementation:n}}function rd(e){if(!e)return ha;e=e._reactInternals;e:{if(pn(e)!==e||e.tag!==1)throw Error(m(170));var t=e;do{switch(t.tag){case 3:t=t.stateNode.context;break e;case 1:if(Zt(t.type)){t=t.stateNode.__reactInternalMemoizedMergedChildContext;break e}}t=t.return}while(t!==null);throw Error(m(171))}if(e.tag===1){var n=e.type;if(Zt(n))return Rl(e,n,t)}return t}function sd(e,t,n,a,r,s,l,d,u){return e=Fi(n,a,!0,e,r,s,l,d,u),e.context=rd(null),n=e.current,a=$t(),r=Sa(n),s=ea(a,r),s.callback=t??null,fa(n,s,r),e.current.lanes=r,Je(e,r,a),nn(e,a),e}function uo(e,t,n,a){var r=t.current,s=$t(),l=Sa(r);return n=rd(n),t.context===null?t.context=n:t.pendingContext=n,t=ea(s,l),t.payload={element:e},a=a===void 0?null:a,a!==null&&(t.callback=a),e=fa(r,t,l),e!==null&&(Ln(e,r,l,s),Hs(e,r,l)),l}function mo(e){if(e=e.current,!e.child)return null;switch(e.child.tag){case 5:return e.child.stateNode;default:return e.child.stateNode}}function od(e,t){if(e=e.memoizedState,e!==null&&e.dehydrated!==null){var n=e.retryLane;e.retryLane=n!==0&&n<t?n:t}}function ji(e,t){od(e,t),(e=e.alternate)&&od(e,t)}function Vp(){return null}var id=typeof reportError=="function"?reportError:function(e){console.error(e)};function Ki(e){this._internalRoot=e}ho.prototype.render=Ki.prototype.render=function(e){var t=this._internalRoot;if(t===null)throw Error(m(409));uo(e,t,null,null)},ho.prototype.unmount=Ki.prototype.unmount=function(){var e=this._internalRoot;if(e!==null){this._internalRoot=null;var t=e.containerInfo;za(function(){uo(null,e,null,null)}),t[Vn]=null}};function ho(e){this._internalRoot=e}ho.prototype.unstable_scheduleHydration=function(e){if(e){var t=Dt();e={blockedOn:null,target:e,priority:t};for(var n=0;n<vt.length&&t!==0&&t<vt[n].priority;n++);vt.splice(n,0,e),n===0&&Qt(e)}};function Gi(e){return!(!e||e.nodeType!==1&&e.nodeType!==9&&e.nodeType!==11)}function go(e){return!(!e||e.nodeType!==1&&e.nodeType!==9&&e.nodeType!==11&&(e.nodeType!==8||e.nodeValue!==" react-mount-point-unstable "))}function ld(){}function $p(e,t,n,a,r){if(r){if(typeof a=="function"){var s=a;a=function(){var w=mo(l);s.call(w)}}var l=sd(t,a,e,0,null,!1,!1,"",ld);return e._reactRootContainer=l,e[Vn]=l.current,Xr(e.nodeType===8?e.parentNode:e),za(),l}for(;r=e.lastChild;)e.removeChild(r);if(typeof a=="function"){var d=a;a=function(){var w=mo(u);d.call(w)}}var u=Fi(e,0,!1,null,null,!1,!1,"",ld);return e._reactRootContainer=u,e[Vn]=u.current,Xr(e.nodeType===8?e.parentNode:e),za(function(){uo(t,u,n,a)}),u}function yo(e,t,n,a,r){var s=n._reactRootContainer;if(s){var l=s;if(typeof r=="function"){var d=r;r=function(){var u=mo(l);d.call(u)}}uo(t,l,e,r)}else l=$p(n,t,e,r,a);return mo(l)}wt=function(e){switch(e.tag){case 3:var t=e.stateNode;if(t.current.memoizedState.isDehydrated){var n=Y(t.pendingLanes);n!==0&&(lt(t,n|1),nn(t,p()),(Ke&6)===0&&(Lr=p()+500,ga()))}break;case 13:za(function(){var a=Zn(e,1);if(a!==null){var r=$t();Ln(a,e,1,r)}}),ji(e,1)}},Mt=function(e){if(e.tag===13){var t=Zn(e,134217728);if(t!==null){var n=$t();Ln(t,e,134217728,n)}ji(e,134217728)}},sn=function(e){if(e.tag===13){var t=Sa(e),n=Zn(e,t);if(n!==null){var a=$t();Ln(n,e,t,a)}ji(e,t)}},Dt=function(){return be},ft=function(e,t){var n=be;try{return be=e,t()}finally{be=n}},jr=function(e,t,n){switch(t){case"input":if(Ea(e,n),t=n.name,n.type==="radio"&&t!=null){for(n=e;n.parentNode;)n=n.parentNode;for(n=n.querySelectorAll("input[name="+JSON.stringify(""+t)+'][type="radio"]'),t=0;t<n.length;t++){var a=n[t];if(a!==e&&a.form===e.form){var r=Rs(a);if(!r)throw Error(m(90));Pr(a),Ea(a,r)}}}break;case"textarea":vn(e,n);break;case"select":t=n.value,t!=null&&aa(e,!!n.multiple,t,!1)}},Kr=Ri,yt=za;var Xp={usingClientEntryPoint:!1,Events:[es,yr,Rs,Ss,Ct,Ri]},hs={findFiberByHostInstance:ja,bundleType:0,version:"18.3.1",rendererPackageName:"react-dom"},Jp={bundleType:hs.bundleType,version:hs.version,rendererPackageName:hs.rendererPackageName,rendererConfig:hs.rendererConfig,overrideHookState:null,overrideHookStateDeletePath:null,overrideHookStateRenamePath:null,overrideProps:null,overridePropsDeletePath:null,overridePropsRenamePath:null,setErrorHandler:null,setSuspenseHandler:null,scheduleUpdate:null,currentDispatcherRef:F.ReactCurrentDispatcher,findHostInstanceByFiber:function(e){return e=ia(e),e===null?null:e.stateNode},findFiberByHostInstance:hs.findFiberByHostInstance||Vp,findHostInstancesForRefresh:null,scheduleRefresh:null,scheduleRoot:null,setRefreshHandler:null,getCurrentFiber:null,reconcilerVersion:"18.3.1-next-f1338f8080-20240426"};if(typeof __REACT_DEVTOOLS_GLOBAL_HOOK__<"u"){var fo=__REACT_DEVTOOLS_GLOBAL_HOOK__;if(!fo.isDisabled&&fo.supportsFiber)try{H=fo.inject(Jp),pe=fo}catch{}}return an.__SECRET_INTERNALS_DO_NOT_USE_OR_YOU_WILL_BE_FIRED=Xp,an.createPortal=function(e,t){var n=2<arguments.length&&arguments[2]!==void 0?arguments[2]:null;if(!Gi(t))throw Error(m(200));return Yp(e,t,null,n)},an.createRoot=function(e,t){if(!Gi(e))throw Error(m(299));var n=!1,a="",r=id;return t!=null&&(t.unstable_strictMode===!0&&(n=!0),t.identifierPrefix!==void 0&&(a=t.identifierPrefix),t.onRecoverableError!==void 0&&(r=t.onRecoverableError)),t=Fi(e,1,!1,null,null,n,!1,a,r),e[Vn]=t.current,Xr(e.nodeType===8?e.parentNode:e),new Ki(t)},an.findDOMNode=function(e){if(e==null)return null;if(e.nodeType===1)return e;var t=e._reactInternals;if(t===void 0)throw typeof e.render=="function"?Error(m(188)):(e=Object.keys(e).join(","),Error(m(268,e)));return e=ia(t),e=e===null?null:e.stateNode,e},an.flushSync=function(e){return za(e)},an.hydrate=function(e,t,n){if(!go(t))throw Error(m(200));return yo(null,e,t,!0,n)},an.hydrateRoot=function(e,t,n){if(!Gi(e))throw Error(m(405));var a=n!=null&&n.hydratedSources||null,r=!1,s="",l=id;if(n!=null&&(n.unstable_strictMode===!0&&(r=!0),n.identifierPrefix!==void 0&&(s=n.identifierPrefix),n.onRecoverableError!==void 0&&(l=n.onRecoverableError)),t=sd(t,null,e,1,n??null,r,!1,s,l),e[Vn]=t.current,Xr(e),a)for(e=0;e<a.length;e++)n=a[e],r=n._getVersion,r=r(n._source),t.mutableSourceEagerHydrationData==null?t.mutableSourceEagerHydrationData=[n,r]:t.mutableSourceEagerHydrationData.push(n,r);return new ho(t)},an.render=function(e,t,n){if(!go(t))throw Error(m(200));return yo(null,e,t,!1,n)},an.unmountComponentAtNode=function(e){if(!go(e))throw Error(m(40));return e._reactRootContainer?(za(function(){yo(null,null,e,!1,function(){e._reactRootContainer=null,e[Vn]=null})}),!0):!1},an.unstable_batchedUpdates=Ri,an.unstable_renderSubtreeIntoContainer=function(e,t,n,a){if(!go(n))throw Error(m(200));if(e==null||e._reactInternals===void 0)throw Error(m(38));return yo(e,t,n,!1,a)},an.version="18.3.1-next-f1338f8080-20240426",an}var yd;function ou(){if(yd)return Ui.exports;yd=1;function c(){if(!(typeof __REACT_DEVTOOLS_GLOBAL_HOOK__>"u"||typeof __REACT_DEVTOOLS_GLOBAL_HOOK__.checkDCE!="function"))try{__REACT_DEVTOOLS_GLOBAL_HOOK__.checkDCE(c)}catch(y){console.error(y)}}return c(),Ui.exports=su(),Ui.exports}var fd;function iu(){if(fd)return vo;fd=1;var c=ou();return vo.createRoot=c.createRoot,vo.hydrateRoot=c.hydrateRoot,vo}var vd=iu(),ze=Xi();const lu="/",cu="/architectures",du="/ontology",pu="/benchmarks",uu="/benchmarks/",mu="/blog",hu="/blog/",bd="v2.3.2",gu="/version.json",Yi="v",yu="footerCeVersion",fu={cache:"no-cache"};function wd(c){const m=(c.startsWith(Yi)?c.slice(1):c).split(".").map(L=>parseInt(L,10)||0);return[m[0]||0,m[1]||0,m[2]||0]}function vu(c,y){const[m,L,B]=wd(c),[I,O,ee]=wd(y);return m!==I?m>I:L!==O?L>O:B>=ee}const bu=({currentRoute:c})=>{const[y,m]=ze.useState(bd),[L,B]=ze.useState(!1),[I,O]=ze.useState(!1);ze.useEffect(()=>{O(!1)},[c]),ze.useEffect(()=>{if(!I)return;const S=Ae=>{Ae.key==="Escape"&&O(!1)},ue=()=>{window.innerWidth>780&&O(!1)},Te=document.body.style.overflow;return document.body.style.overflow="hidden",window.addEventListener("keydown",S),window.addEventListener("resize",ue),()=>{document.body.style.overflow=Te,window.removeEventListener("keydown",S),window.removeEventListener("resize",ue)}},[I]),ze.useEffect(()=>{const S=()=>{B(window.scrollY>8)};return window.addEventListener("scroll",S,{passive:!0}),S(),()=>window.removeEventListener("scroll",S)},[]),ze.useEffect(()=>{fetch(gu,fu).then(S=>S.ok?S.json():null).then(S=>{const ue=S&&(S.tag_name||S.version);if(ue){const Te=ue.startsWith(Yi)?ue:`${Yi}${ue}`;if(vu(Te,bd)){m(Te);const Ae=document.getElementById(yu);Ae&&(Ae.textContent=Te)}}}).catch(()=>{})},[c]);const ee=c===lu,z=c===cu,Z=c===du,ae=c===pu||c.startsWith(uu),ie=c===mu||c.startsWith(hu),Se=ee?"#playground":"/#playground",q=ee?"#gates":"/#gates";return i.jsxs(i.Fragment,{children:[i.jsx("a",{className:"skip-link",href:"#main-content",children:"Skip to content"}),i.jsx("header",{className:`site-nav${L||I?" is-scrolled":""}`,children:i.jsxs("div",{className:"wrap nav-bar",children:[i.jsxs("a",{href:"/",className:"wordmark","aria-label":"CodeExplorer home",onClick:()=>O(!1),children:[i.jsxs("svg",{className:"wordmark-glyph",viewBox:"0 0 32 32","aria-hidden":"true",children:[i.jsx("circle",{cx:"16",cy:"16",r:"13",fill:"none",stroke:"currentColor",strokeWidth:"1.5",strokeDasharray:"2 3"}),i.jsx("circle",{cx:"16",cy:"16",r:"7.5",fill:"none",stroke:"currentColor",strokeWidth:"1.5",opacity:".55"}),i.jsx("circle",{cx:"16",cy:"16",r:"3",fill:"var(--signal)"}),i.jsx("circle",{cx:"27.2",cy:"9.5",r:"2",fill:"var(--svc)"}),i.jsx("circle",{cx:"6",cy:"22",r:"2",fill:"var(--db)"})]}),i.jsx("span",{children:"CodeExplorer"})]}),i.jsx("nav",{"aria-label":"Primary",children:i.jsxs("ul",{className:"nav-links",children:[i.jsx("li",{className:"nav-anchor-item",children:i.jsx("a",{href:Se,children:"Query"})}),i.jsx("li",{className:"nav-anchor-item",children:i.jsx("a",{href:q,children:"Gates"})}),i.jsx("li",{children:i.jsx("a",{href:"/architectures","aria-current":z?"page":void 0,children:"Architectures"})}),i.jsx("li",{children:i.jsx("a",{href:"/ontology","aria-current":Z?"page":void 0,children:"Ontology"})}),i.jsx("li",{children:i.jsx("a",{href:"/benchmarks","aria-current":ae?"page":void 0,children:"Benchmarks"})}),i.jsx("li",{children:i.jsx("a",{href:"/blog","aria-current":ie?"page":void 0,children:"Blog"})})]})}),i.jsxs("div",{className:"nav-actions",children:[i.jsxs("div",{className:"nav-meta",children:[i.jsx("a",{href:"https://github.com/vmikhailov/code-explorer",target:"_blank",rel:"noopener",className:"nav-icon-link","aria-label":"CodeExplorer on GitHub",title:"GitHub",children:i.jsx("svg",{className:"nav-github-icon",viewBox:"0 0 24 24","aria-hidden":"true",children:i.jsx("path",{d:"M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.58.11.79-.25.79-.56 0-.28-.01-1.02-.02-2-3.2.7-3.87-1.54-3.87-1.54-.52-1.33-1.28-1.69-1.28-1.69-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.76 2.7 1.25 3.36.96.1-.75.4-1.25.73-1.54-2.55-.29-5.24-1.28-5.24-5.69 0-1.26.45-2.29 1.19-3.09-.12-.29-.52-1.46.11-3.05 0 0 .97-.31 3.18 1.18a11.06 11.06 0 0 1 5.79 0c2.21-1.49 3.18-1.18 3.18-1.18.63 1.59.23 2.76.11 3.05.74.8 1.19 1.83 1.19 3.09 0 4.42-2.69 5.39-5.26 5.68.41.36.78 1.06.78 2.14 0 1.55-.01 2.79-.01 3.17 0 .31.21.68.8.56A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5Z"})})}),i.jsx("a",{href:"https://github.com/vmikhailov/code-explorer/releases/latest",target:"_blank",rel:"noopener",className:"nav-version",id:"heroReleaseBadge","aria-label":"Latest CodeExplorer release",children:y})]}),i.jsx("button",{type:"button",className:"nav-burger","aria-label":I?"Close navigation menu":"Open navigation menu","aria-expanded":I,"aria-controls":"mobile-nav-drawer",onClick:()=>O(S=>!S),children:i.jsx("svg",{className:"nav-burger-icon",viewBox:"0 0 24 24","aria-hidden":"true",children:I?i.jsx("path",{d:"M6 6L18 18M18 6L6 18",stroke:"currentColor",strokeWidth:"2",strokeLinecap:"round"}):i.jsx("path",{d:"M4 7H20M4 12H20M4 17H20",stroke:"currentColor",strokeWidth:"2",strokeLinecap:"round"})})})]})]})}),I&&i.jsx("div",{id:"mobile-nav-drawer",className:"mobile-nav-backdrop",role:"dialog","aria-modal":"true","aria-label":"Mobile navigation",onClick:S=>{S.target===S.currentTarget&&O(!1)},children:i.jsxs("nav",{className:"mobile-nav-panel","aria-label":"Mobile primary",children:[i.jsxs("ul",{className:"mobile-nav-links",children:[i.jsx("li",{children:i.jsx("a",{href:Se,onClick:()=>O(!1),children:"Query"})}),i.jsx("li",{children:i.jsx("a",{href:q,onClick:()=>O(!1),children:"Gates"})}),i.jsx("li",{children:i.jsx("a",{href:"/architectures","aria-current":z?"page":void 0,onClick:()=>O(!1),children:"Architectures"})}),i.jsx("li",{children:i.jsx("a",{href:"/ontology","aria-current":Z?"page":void 0,onClick:()=>O(!1),children:"Ontology"})}),i.jsx("li",{children:i.jsx("a",{href:"/benchmarks","aria-current":ae?"page":void 0,onClick:()=>O(!1),children:"Benchmarks"})}),i.jsx("li",{children:i.jsx("a",{href:"/blog","aria-current":ie?"page":void 0,onClick:()=>O(!1),children:"Blog"})})]}),i.jsxs("div",{className:"mobile-nav-foot",children:[i.jsx("a",{href:"https://github.com/vmikhailov/code-explorer",target:"_blank",rel:"noopener",onClick:()=>O(!1),children:"GitHub"}),i.jsx("a",{href:"https://github.com/vmikhailov/code-explorer/releases/latest",target:"_blank",rel:"noopener",className:"mobile-nav-ver",onClick:()=>O(!1),children:y}),i.jsx("a",{href:"/rss.xml",onClick:()=>O(!1),children:"RSS Feed"})]})]})})]})},wu="v2.3.2",Su=({versionLabel:c=wu})=>i.jsx("footer",{className:"site-footer",children:i.jsxs("div",{className:"wrap footer-grid",children:[i.jsxs("div",{className:"footer-brand",children:[i.jsx("a",{href:"/",className:"wordmark-text",children:"CodeExplorer"}),i.jsx("p",{children:"Local code architecture graph for VS Code, MCP coding agents, and CI invariant checks. Free and open source under the MIT License."})]}),i.jsxs("ul",{className:"footer-links",children:[i.jsx("li",{children:i.jsx("a",{href:"https://github.com/vmikhailov/code-explorer",target:"_blank",rel:"noopener",children:"GitHub"})}),i.jsx("li",{children:i.jsx("a",{href:"https://marketplace.visualstudio.com/items?itemName=vmikhailov.code-explorer-vscode",target:"_blank",rel:"noopener",children:"VS Code Marketplace"})}),i.jsx("li",{children:i.jsx("a",{href:"https://open-vsx.org/extension/vmikhailov/code-explorer-vscode",target:"_blank",rel:"noopener",children:"Open VSX Registry"})}),i.jsx("li",{children:i.jsx("a",{href:"/benchmarks",children:"Benchmarks"})}),i.jsx("li",{children:i.jsx("a",{href:"/blog",children:"Blog"})}),i.jsx("li",{children:i.jsx("a",{href:"/rss.xml",children:"RSS Feed"})}),i.jsx("li",{children:i.jsx("a",{href:"/ontology",children:"Graph ontology"})}),i.jsx("li",{children:i.jsx("a",{href:"/architectures",children:"Architecture gate packs"})}),i.jsx("li",{children:i.jsx("a",{href:"https://github.com/vmikhailov/homebrew-tap",target:"_blank",rel:"noopener",children:"Homebrew (vmikhailov/tap)"})}),i.jsx("li",{children:i.jsx("a",{href:"https://github.com/vmikhailov/code-explorer/releases",target:"_blank",rel:"noopener",children:"Release notes"})}),i.jsx("li",{children:i.jsx("a",{href:"/privacy",children:"Privacy Policy"})})]}),i.jsx("p",{className:"footer-version",id:"footerCeVersion",children:c})]})}),ku=({currentRoute:c,children:y,afterFooter:m})=>i.jsxs(i.Fragment,{children:[i.jsx(bu,{currentRoute:c}),y,i.jsx(Su,{}),m]}),Xa={"/":{routePath:"/",pageKind:"home",title:"CodeExplorer (ce): Live Architecture Maps, Agent MCP & CI Gates",description:"Map services and SQL tables from source code in VS Code, query call chains and data lineage via MCP, and check architectural rules in CI.",canonical:"https://code-explorer.app/",ogUrl:"https://code-explorer.app/",ogTitle:"CodeExplorer (ce): Live Architecture Maps, Agent MCP & CI Gates",ogDescription:"Architecture maps in VS Code, structural MCP tools for coding agents, and CI invariant checks.",mainHtml:`<!-- 1. Hero: split layout with dissolving radial orbit map -->
    <section class="hero" aria-labelledby="hero-title">
      <div class="wrap hero-grid">
        <div class="hero-copy">
          <h1 id="hero-title" class="display">Understand, query, and guard your architecture. <span class="tone-accent">For you and your agent.</span></h1>
          <p class="hero-lede">
            CodeExplorer gives you and your coding agent the ability to see your architecture and control it deterministically. Turn any codebase into a live map of how your services, APIs, queues, and data actually connect, completely locally, without your code ever leaving your machine.
          </p>
          <div class="hero-actions" role="group" aria-label="Get started with CodeExplorer">
            <a href="#install" class="btn btn--primary" data-install-tab="Homebrew">Install CLI</a>
            <a href="#install" class="btn" data-install-tab="VS Code">VS Code Extension</a>
            <a href="/benchmarks" class="link-quiet hero-bench-link">Benchmarks</a>
          </div>
          <ul class="hero-facts">
            <li>Open source, MIT</li>
            <li>Runs 100% locally</li>
            <li>54 languages &amp; formats</li>
            <li>19 MCP tools</li>
          </ul>
        </div>

        <figure class="hero-map" data-lightbox-src="/all_services.webp?v=3" title="Click to enlarge System Architecture Map">
          <picture>
            <source srcset="/all_services.webp?v=3" type="image/webp">
            <img src="/all_services.png?v=3" width="2500" height="2500" alt="CodeExplorer orbit map of services, queues, and SQL tables built from source code" fetchpriority="high">
          </picture>
          <figcaption class="map-caption">
            <span class="map-legend">
              <span class="key key--svc">Services</span>
              <span class="key key--queue">Queues</span>
              <span class="key key--db">Databases</span>
            </span>
            <span class="map-source">Built straight from source code. Click map to enlarge.</span>
          </figcaption>
        </figure>
      </div>
    </section>

    <!-- 2. One graph, three readers -->
    <section class="section" id="readers" aria-labelledby="readers-title">
      <div class="wrap">
        <div class="section-head">
          <h2 id="readers-title" class="h2">One graph for engineers and AI agents.</h2>
          <p class="section-lede">
            CodeExplorer scans your repository once into <code>.ce/graph.db</code> so your IDE, coding agent, and pull-request checks read the same structural graph.
          </p>
        </div>

        <div class="readers">
          <div class="reader-list" role="tablist" aria-label="How CodeExplorer is used" aria-orientation="vertical">
            <button type="button" role="tab" class="reader-tab" id="tab-you" aria-controls="panel-you" aria-selected="true">
              <span class="reader-num">01</span>
              <span class="reader-text">
                <span class="reader-title">Understand It Yourself</span>
                <span class="reader-desc">Service, REST/gRPC, message queue, and SQL table diagrams built straight from source code, without hand-maintained schemas going stale.</span>
              </span>
            </button>
            <button type="button" role="tab" class="reader-tab" id="tab-agent" aria-controls="panel-agent" aria-selected="false" tabindex="-1">
              <span class="reader-num">02</span>
              <span class="reader-text">
                <span class="reader-title">Give Memory to Your AI</span>
                <span class="reader-desc">Attach <code>ce mcp</code> to Claude Code or Cursor. Your agent queries exact call chains, one-shot task context packs, and blast radius in milliseconds instead of blind <code>grep</code>.</span>
              </span>
            </button>
            <button type="button" role="tab" class="reader-tab" id="tab-ci" aria-controls="panel-ci" aria-selected="false" tabindex="-1">
              <span class="reader-num">03</span>
              <span class="reader-text">
                <span class="reader-title">Guard Architecture in CI</span>
                <span class="reader-desc">Enforce custom and built-in architectural rules on every PR. Freeze existing legacy debt as a baseline ratchet (<code>ce gate ratchet</code>) so CI stays green while blocking new violations.</span>
              </span>
            </button>
          </div>

          <div class="reader-stage">
            <div class="reader-panel" role="tabpanel" id="panel-you" aria-labelledby="tab-you">
              <img class="shot" src="/project_flow.png?v=2" width="2699" height="2033" loading="lazy" data-lightbox-src="/project_flow.png?v=2" title="Click to enlarge Project Flow view" alt="CodeExplorer Project Flow view in VS Code showing a service with its PostgreSQL tables, Pub/Sub topics, cache, and libraries">
            </div>

            <div class="reader-panel" role="tabpanel" id="panel-agent" aria-labelledby="tab-agent" hidden>
              <div class="transcript">
                <div class="transcript-top">
                  <span>stdio MCP · <code>ce mcp</code></span>
                  <button type="button" class="link-quiet" data-copy-mcp>Copy MCP JSON</button>
                </div>
                <p class="t-user">Who breaks if I change <code>PaymentProcessor.ChargeAsync</code>?</p>
                <div class="t-call">
                  <span class="t-label">tool call</span>
                  <code>get_call_chain(symbol: "ChargeAsync", direction: "callers", depth: 4)</code>
                </div>
                <div class="t-result">
                  <span class="t-label">result · 4 rows in 3.8 ms</span>
                  <ol class="t-rows">
                    <li><code>CaptureOrderHandler.Handle</code><span>1 hop</span></li>
                    <li><code>CheckoutController.SubmitOrder</code><span>2 hops</span></li>
                    <li><code>RenewalConsumer.Consume</code><span>2 hops</span></li>
                    <li><code>MobileCheckoutEndpoint.Execute</code><span>3 hops</span></li>
                  </ol>
                </div>
                <p class="t-agent">Four callers across Billing, Orders, Subscriptions, and the mobile gateway. I will update the two direct callers and verify the renewal consumer tests.</p>
              </div>
            </div>

            <div class="reader-panel" role="tabpanel" id="panel-ci" aria-labelledby="tab-ci" hidden>
              <pre class="terminal"><span class="dim"># 1. Index polyglot workspace into .ce/graph.db</span>
<span class="dim">$</span> ce scan --init
<span class="ok">Indexed 452 modules, 18,420 types, 142,810 edges in 3.4s</span>

<span class="dim"># 2. Check Semantic Invariant Gates &amp; affected tests</span>
<span class="dim">$</span> ce gate check &amp;&amp; ce test impact --git -f commands
<span class="ok">pass</span>  SIG-CA-B-001  Domain Layer Must Not Reference Infrastructure
<span class="ok">pass</span>  SIG-DDD-001   No Shared Table Writes Across Services
<span class="bad">fail</span>  SIG-AST-012   No Blocking .Result or .Wait() Inside Async Functions
        Payments.Api.WebhookController.HandleStripeAsync
        <span class="dim">src/Payments.Api/Controllers/WebhookController.cs:112</span>

<span class="bad">1 new violation.</span> <span class="dim">2 legacy violations tolerated by baseline. Exit 1.</span></pre>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- 3. Proof: paired agent benchmarks -->
    <section class="section section--deep" id="benchmark" aria-labelledby="proof-title">
      <div class="wrap">
        <div class="proof-grid">
          <div class="proof-lead">
            <h2 id="proof-title" class="h2">Stop letting agents guess in the dark.</h2>
            <p class="big-number" data-bind="index.card_speed_comp">~7.0×</p>
            <p class="big-number-label">faster time to answer</p>
            <p class="proof-note" data-bind="index.card_speed_copy">Answered in 1m 33s vs 9m 15s on twentyhq/twenty (7 vs 28 turns) and 4m 16s vs 29m 52s across 324 services (18 vs 285 turns).</p>
            <p class="proof-stat-inline">
              <strong class="ok" data-bind="index.card_recall_stat">100% recall</strong> on paired architectural audits (<strong class="ok" data-bind="index.card_arch_recall">~98%</strong> across ORM queries, raw SQL tables, and message broker topics where AST-only indexers and <code>ripgrep</code> miss callers and services).
            </p>
            <a href="/benchmarks" class="link-quiet">Explore all 10 benchmark reports</a>
          </div>

          <div class="races">
            <article class="race">
              <div class="race-head">
                <h3 class="race-title" data-bind-html="index.cs01_head_html">Case 01: <code>twentyhq/twenty</code> (24,527 files)</h3>
                <a href="/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty" class="link-quiet">Report</a>
              </div>
              <div class="race-row">
                <div class="race-meta">
                  <span class="race-who"><code>codebase-memory-mcp</code> + AST scripts</span>
                  <span class="race-val" data-bind="index.cs01_cbm_val">9m 15s, 28 turns, 3.4% graph recall (13/381)</span>
                </div>
                <div class="bar"><span class="bar-fill bar-fill--other" style="--w: 1"></span></div>
              </div>
              <div class="race-row race-row--ce">
                <div class="race-meta">
                  <span class="race-who race-who--ce">CodeExplorer MCP</span>
                  <span class="race-val" data-bind="index.cs01_ce_val">1m 33s (~6.0× faster), 7 turns, 100% recall (381/381)</span>
                </div>
                <div class="bar"><span class="bar-fill bar-fill--ce" style="--w: 0.168"></span></div>
              </div>
              <p class="race-foot">
                Recall across 381 ground-truth items: <span data-bind="index.cs01_cbm_rec">3.4% (13/381) from CBM graph</span> vs <strong data-bind="index.cs01_ce_rec">100% (381/381) directly from graph.db</strong> (0 source file reads).
              </p>
            </article>

            <article class="race">
              <div class="race-head">
                <h3 class="race-title" data-bind-html="index.cs02_head_html">Case 02: 324-service workspace (13,782 files)</h3>
                <a href="/benchmarks/02-enterprise-microservices-deep-audit" class="link-quiet">Report</a>
              </div>
              <div class="race-row">
                <div class="race-meta">
                  <span class="race-who" data-bind-html="index.cs02_rg_label_html"><code>ripgrep</code> + Python scripts</span>
                  <span class="race-val" data-bind="index.cs02_rg_val">29m 52s, 285 turns, ~82% recall (missed 9 services)</span>
                </div>
                <div class="bar"><span class="bar-fill bar-fill--other" style="--w: 1"></span></div>
              </div>
              <div class="race-row race-row--ce">
                <div class="race-meta">
                  <span class="race-who race-who--ce" data-bind-html="index.cs02_ce_label"><code>CodeExplorer</code> (10 CLI commands + 16 file reads, 0 scripts, 0 compactions)</span>
                  <span class="race-val" data-bind="index.cs02_ce_val">4m 16s (~7.0× faster), 18 turns, 100% recall (0 missed)</span>
                </div>
                <div class="bar"><span class="bar-fill bar-fill--ce" style="--w: 0.143"></span></div>
              </div>
              <p class="race-foot">Paired agent runs with identical system prompts. Bars show wall-clock time to answer.</p>
            </article>
          </div>
        </div>
      </div>
    </section>

    <!-- 4. Cypher Query Playground -->
    <section class="section" id="playground" aria-labelledby="query-title">
      <div class="wrap">
        <div class="section-head">
          <h2 id="query-title" class="h2">Query your architecture with Cypher.</h2>
          <p class="section-lede">
            Ask structural and cross-service questions in Cypher instead of chaining grep across dozens of files.
          </p>
        </div>

        <div class="bench">
          <div class="chips" role="tablist" aria-label="Cypher query presets">
            <button type="button" role="tab" class="chip active" data-preset="blast_radius" aria-selected="true">Blast Radius (*1..4)</button>
            <button type="button" role="tab" class="chip" data-preset="cqrs_pipeline" aria-selected="false" tabindex="-1">CQRS Command to Handler</button>
            <button type="button" role="tab" class="chip" data-preset="api_to_db" aria-selected="false" tabindex="-1">Service to SQL Lineage</button>
            <button type="button" role="tab" class="chip" data-preset="cyclic_deps" aria-selected="false" tabindex="-1">Cross-Module Cycles</button>
          </div>

          <div class="bench-split">
            <div class="pane">
              <div class="pane-head">
                <span id="queryPresetTag" class="measured">blast_radius.cypher</span>
                <button type="button" class="link-quiet" data-copy-query>Copy CLI Command</button>
              </div>
              <pre class="code" id="queryCodeArea"><span class="syn-kw">MATCH</span> path = (caller:Function)-[:CALLS*<span class="syn-num">1..4</span>]-&gt;
      (target:Function {name: <span class="syn-str">"ChargeAsync"</span>})
<span class="syn-kw">RETURN</span> caller.symbol <span class="syn-kw">AS</span> UpstreamCaller,
       <span class="syn-fn">length</span>(path) <span class="syn-kw">AS</span> Hops
<span class="syn-kw">ORDER BY</span> Hops <span class="syn-kw">ASC</span>
<span class="syn-kw">LIMIT</span> <span class="syn-num">10</span></pre>
              <p class="pane-foot" id="queryExplanation">Finds upstream callers within 4 hops that reach PaymentProcessor.ChargeAsync.</p>
            </div>

            <div class="pane">
              <div class="pane-head">
                <span>Execution Result (SQLite Graph Engine)</span>
                <span class="measured ok" id="queryTimingBadge">4 rows in 3.8 ms</span>
              </div>
              <div class="table-wrap" id="queryResultsArea">
                <table class="table">
                  <thead><tr><th>UpstreamCaller</th><th>Hops</th></tr></thead>
                  <tbody>
                    <tr><td>Billing.Application.Commands.CaptureOrderHandler.Handle</td><td>1</td></tr>
                    <tr><td>Orders.Api.Controllers.CheckoutController.SubmitOrder</td><td>2</td></tr>
                    <tr><td>Subscriptions.Worker.Consumers.RenewalConsumer.Consume</td><td>2</td></tr>
                    <tr><td>Gateway.Bff.Endpoints.MobileCheckoutEndpoint.Execute</td><td>3</td></tr>
                  </tbody>
                </table>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- 5. Semantic Invariant Gates + 5 Presets + Ratchet + GitHub Actions YAML -->
    <section class="section" id="gates" aria-labelledby="gates-title">
      <div class="wrap">
        <div class="section-head">
          <h2 id="gates-title" class="h2">Semantic Invariant Gates: architectural checks in CI.</h2>
          <p class="section-lede">
            Linters inspect one file at a time. Semantic Invariant Gates (SIG) check dependencies and dataflow across the full 5-layer graph, with a SHA-256 baseline ratchet so legacy violations stay frozen while new ones fail the build.
          </p>
        </div>

        <div class="chips-bar">
          <div class="chips" role="tablist" aria-label="Semantic Invariant Gate presets">
            <button type="button" role="tab" class="chip active" data-gate-preset="boundaries" aria-selected="true">1. Clean Architecture Boundary</button>
            <button type="button" role="tab" class="chip" data-gate-preset="topology" aria-selected="false" tabindex="-1">2. Shared SQL Table Coupling</button>
            <button type="button" role="tab" class="chip" data-gate-preset="visitor" aria-selected="false" tabindex="-1">3. Async Deadlock (.Result)</button>
            <button type="button" role="tab" class="chip" data-gate-preset="literal" aria-selected="false" tabindex="-1">4. Hardcoded URLs &amp; Literals</button>
            <button type="button" role="tab" class="chip" data-gate-preset="ratchet" aria-selected="false" tabindex="-1">5. Legacy Baseline Ratchet</button>
          </div>
          <a href="/architectures" class="link-quiet">Architecture Gate Packs</a>
        </div>

        <div class="gate-split">
          <div class="pane">
            <div class="pane-head">
              <span id="gateFileLabel" class="measured">.ce/gates/domain-purity.yaml</span>
              <button type="button" class="link-quiet" data-copy-gate>Copy Gate YAML</button>
            </div>
            <pre class="code" id="gateYamlArea"><span class="syn-kw">id:</span> <span class="syn-str">SIG-CA-B-001</span>
<span class="syn-kw">name:</span> <span class="syn-str">Domain Layer Must Not Reference Infrastructure</span>
<span class="syn-kw">severity:</span> <span class="syn-fn">Error</span>
<span class="syn-kw">target:</span> <span class="syn-str">"{inf.name}"</span>
<span class="syn-kw">message:</span> <span class="syn-str">"Domain type '{d.name}' references infrastructure type '{inf.name}'"</span>
<span class="syn-kw">query:</span> |-
  <span class="syn-kw">MATCH</span> (d:Type)-[:DEPENDS_ON|INHERITS|IMPLEMENTS]-&gt;(inf:Type)
  <span class="syn-kw">WHERE</span> d.file_path <span class="syn-kw">CONTAINS</span> <span class="syn-str">"/Domain/"</span>
    <span class="syn-kw">AND</span> (inf.file_path <span class="syn-kw">CONTAINS</span> <span class="syn-str">"/Infrastructure/"</span>
      <span class="syn-kw">OR</span> inf.symbol <span class="syn-kw">CONTAINS</span> <span class="syn-str">"DbContext"</span>)
  <span class="syn-kw">RETURN</span> d, inf</pre>
            <p class="pane-foot" id="gateDescriptionText">Blocks any type inside a Domain module from referencing Infrastructure or EF Core types.</p>
          </div>

          <div class="pane">
            <div class="pane-head">
              <span>Gate Evaluation Output</span>
              <span class="measured bad" id="gateStatusBadge">Exit 1 · 2 violations</span>
            </div>
            <div class="violations-list" id="gateViolationsArea">
              <div class="violation">
                <span class="violation-rule bad">SIG-CA-B-001 · Error</span>
                <span class="violation-target">Orders.Domain.Aggregates.Order -&gt; Orders.Infrastructure.Persistence.OrderDbContext</span>
                <span class="violation-loc">src/Orders.Domain/Aggregates/Order.cs:84</span>
              </div>
              <div class="violation">
                <span class="violation-rule bad">SIG-CA-B-001 · Error</span>
                <span class="violation-target">Billing.Domain.Services.InvoiceCalculator -&gt; Billing.Infrastructure.Http.TaxRateClient</span>
                <span class="violation-loc">src/Billing.Domain/Services/InvoiceCalculator.cs:41</span>
              </div>
            </div>
          </div>
        </div>

        <ol class="ratchet">
          <li>
            <span class="ratchet-step">Author YAML rules</span>
            <span class="ratchet-copy">Place invariant rules in <code>.ce/gates/*.yaml</code> or scaffold defaults with <code>ce gate init</code>.</span>
          </li>
          <li>
            <span class="ratchet-step">Snapshot brownfield debt</span>
            <span class="ratchet-copy">Run <code>ce gate ratchet --update</code> to record SHA-256 fingerprints of existing legacy violations in <code>.ce/baselines/*.json</code>.</span>
          </li>
          <li>
            <span class="ratchet-step">Block net-new violations</span>
            <span class="ratchet-copy"><code>ce gate check</code> passes when only baselined debt is present and exits with code 1 when a PR introduces a new violation.</span>
          </li>
          <li>
            <span class="ratchet-step">Auto-tighten as code heals</span>
            <span class="ratchet-copy">Whenever a baselined violation is fixed, re-running the ratchet lowers the ceiling so resolved debt cannot return.</span>
          </li>
        </ol>

        <div class="pane ci-card">
          <div class="pane-head">
            <span>GitHub Actions CI Pipeline</span>
            <code class="measured dim">.github/workflows/architecture-gates.yml</code>
          </div>
          <pre class="code"><span class="syn-kw">name:</span> Architecture Invariant Gates
<span class="syn-kw">on:</span> [pull_request]

<span class="syn-kw">jobs:</span>
  <span class="syn-fn">invariant-gates:</span>
    <span class="syn-kw">runs-on:</span> ubuntu-latest
    <span class="syn-kw">steps:</span>
      - <span class="syn-kw">uses:</span> actions/checkout@v4
      - <span class="syn-kw">name:</span> Install CodeExplorer CLI
        <span class="syn-kw">run:</span> curl -fsSL https://code-explorer.app/install.sh | sh
      - <span class="syn-kw">name:</span> Build Graph &amp; Verify Invariant Gates
        <span class="syn-kw">run:</span> |
          ~/.local/bin/ce scan --init
          ~/.local/bin/ce gate check --format sarif &gt; results.sarif</pre>
        </div>
      </div>
    </section>

    <!-- 6. Languages & Ontology -->
    <section class="section" id="languages" aria-labelledby="languages-title">
      <div class="wrap">
        <div class="section-head section-head--row">
          <div>
            <h2 id="languages-title" class="h2">Five-layer graph ontology across 54 languages &amp; formats.</h2>
            <p class="section-lede">
              Every node and relationship in <code>.ce/graph.db</code> belongs to one of five layers, from files on disk up to services, queues, SQL tables, and bounded contexts.
            </p>
          </div>
          <a href="/ontology" class="link-quiet">Explore all 38 entities &amp; 56 relationships</a>
        </div>

        <ul class="langs" aria-label="Supported programming languages">
          <li><span class="lang">C# / .NET</span><span class="fw">ASP.NET Core, EF Core, Dapper, MassTransit</span></li>
          <li><span class="lang">Java &amp; Groovy</span><span class="fw">Spring, Quarkus, Seam/JSF, GWT, Hibernate, Liquibase</span></li>
          <li><span class="lang">Kotlin</span><span class="fw">Spring, Ktor, Exposed, Coroutines</span></li>
          <li><span class="lang">TypeScript / JS</span><span class="fw">NestJS, Next.js, Express, TypeORM, Prisma</span></li>
          <li><span class="lang">Go</span><span class="fw">Gin, Echo, gRPC-Gateway, GORM, sqlx</span></li>
          <li><span class="lang">Python</span><span class="fw">FastAPI, Django, Flask, SQLAlchemy, Celery</span></li>
          <li><span class="lang">Rust</span><span class="fw">Axum, Actix, Tonic gRPC, SQLx, Diesel</span></li>
          <li><span class="lang">PHP</span><span class="fw">Symfony, Laravel, Doctrine, Nette</span></li>
          <li><span class="lang">Perl</span><span class="fw">DBI, Mojolicious, Dancer2, LWP</span></li>
          <li><span class="lang">ColdFusion</span><span class="fw">CFML components, cfquery SQL lineage</span></li>
          <li><span class="lang">SQL</span><span class="fw">PostgreSQL, T-SQL, MySQL, ClickHouse, BigQuery</span></li>
          <li><span class="lang">Terraform &amp; IaC</span><span class="fw">HCL, Terragrunt, Bicep, CloudFormation, K8s, Helm</span></li>
          <li><span class="lang">C / C++ &amp; Zig</span><span class="fw">CMake, Make, Bazel, header &amp; call graphs</span></li>
          <li><span class="lang">Ruby, Swift &amp; Dart</span><span class="fw">Rails, ActiveRecord, SwiftPM, Flutter</span></li>
          <li><span class="lang">Elixir, F# &amp; Scala</span><span class="fw">Phoenix, Ecto, Giraffe, Akka, sbt, Mix</span></li>
        </ul>

        <div class="pane ci-card">
          <div class="pane-head">
            <span>Pluggable YAML Framework Detectors &amp; Coverage Diagnostics</span>
            <code class="measured dim">.ce/detectors/custom-bus.yaml</code>
          </div>
          <pre class="code"><span class="syn-kw">schema_version:</span> <span class="syn-num">1</span>
<span class="syn-kw">id:</span> <span class="syn-str">internal-rpc-bus</span>
<span class="syn-kw">name:</span> <span class="syn-str">Internal RPC &amp; Event Bus</span>
<span class="syn-kw">languages:</span> [java, kotlin, typescript]
<span class="syn-kw">packages:</span> [<span class="syn-str">"com.acme.platform:rpc-bus*"</span>]
<span class="syn-kw">messaging_brokers:</span>
  - <span class="syn-kw">protocol:</span> <span class="syn-str">acme-bus</span>
    <span class="syn-kw">listener_annotations:</span> [BusSubscriber]
    <span class="syn-kw">publish_methods:</span> [publishEvent]</pre>
          <p class="pane-foot">Spot uncovered legacy or internal packages with <code>ce doctor --gaps</code>, drop a declarative YAML detector into <code>.ce/detectors/</code>, and validate with <code>ce detector validate</code> without recompiling.</p>
        </div>
      </div>
    </section>

    <!-- 7. Install -->
    <section class="section section--install" id="install" aria-labelledby="install-title">
      <div class="wrap install-grid">
        <div>
          <h2 id="install-title" class="h2">Install in thirty seconds.</h2>
          <p class="section-lede">
            Single native binary. Runs locally on your machine and CI runners with no account, cloud dependencies, or source code uploads.
          </p>
        </div>

        <div class="install">
          <div class="chips" role="tablist" aria-label="Install method">
            <button type="button" role="tab" class="chip active" aria-selected="true" data-cmd="brew install vmikhailov/tap/ce" data-note="Install native binary via Homebrew on macOS (Apple Silicon & Intel) or Linux.">Homebrew</button>
            <button type="button" role="tab" class="chip" aria-selected="false" tabindex="-1" data-cmd="code --install-extension vmikhailov.code-explorer-vscode" data-note="Install from VS Code Marketplace or Open VSX (ships with the native ce binary bundled inside).">VS Code</button>
            <button type="button" role="tab" class="chip" aria-selected="false" tabindex="-1" data-cmd="irm https://code-explorer.app/install.ps1 | iex" data-note="Download and install the standalone native Windows binary in PowerShell.">Windows</button>
            <button type="button" role="tab" class="chip" aria-selected="false" tabindex="-1" data-cmd="curl -fsSL https://code-explorer.app/install.sh | sh" data-note="Install the standalone native binary on Linux or macOS directly to ~/.local/bin/ce.">curl</button>
          </div>
          <div class="install-cmd">
            <code id="install-cmd">brew install vmikhailov/tap/ce</code>
            <button type="button" class="btn btn--primary btn--sm" data-copy-install>Copy</button>
          </div>
          <p class="install-note" id="install-note">Install native binary via Homebrew on macOS (Apple Silicon &amp; Intel) or Linux.</p>
          <div class="next-steps">
            <p><code>ce scan --init</code> (or <code>ce init; ce scan</code>) initializes and indexes the repository into <code>.ce/graph.db</code>.</p>
            <p><code>ce context "&lt;task&gt;"</code> builds a one-shot context pack for an issue.</p>
            <p><code>ce doctor --gaps</code> checks index health, parse errors, and uncovered frameworks.</p>
            <p><code>ce mcp</code> starts the Model Context Protocol server over <code>stdio</code>.</p>
            <p><code>ce gate check</code> evaluates Semantic Invariant Gates in CI.</p>
          </div>
        </div>
      </div>
    </section>`},"/architectures":{routePath:"/architectures",pageKind:"architectures",title:"CodeExplorer (ce) Architecture Encyclopedia & Gate Packs",description:"Interactive catalog of software architectures with downloadable Cypher Semantic Invariant Gate (SIG) packs for Clean Architecture, Hexagonal, Modular Monolith, Vertical Slice, Feature-Sliced Design, and Microservices.",canonical:"https://code-explorer.app/architectures",ogUrl:"https://code-explorer.app/architectures",ogTitle:"CodeExplorer Architecture Encyclopedia & Gate Packs",ogDescription:"Pick an architectural style, inspect its dependency rules, and download executable Cypher gate packs.",mainHtml:`<section id="workbench" class="hero-stage">
      <div class="wrap">
        <div class="stage-intro">
          <div>
            <h1 class="hero-title">Architecture rules you can execute.</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Select an architecture, inspect its layer rules, and install its gates.
            </p>
            <div class="hero-controls">
              <a href="#invariants" class="btn btn--primary">Inspect Gate YAML</a>
              <button type="button" id="hero-download-btn" class="btn">Download Selected Pack</button>
            </div>
          </div>
        </div>

        <div class="arch-switcher" role="tablist" aria-label="Architectural styles">
          <button type="button" role="tab" class="arch-tab" aria-selected="true" data-pack="clean-architecture">
            <span>Clean Architecture</span>
            <span class="arch-tab-count">5 gates</span>
          </button>
          <button type="button" role="tab" class="arch-tab" aria-selected="false" data-pack="hexagonal">
            <span>Hexagonal Architecture</span>
            <span class="arch-tab-count">4 gates</span>
          </button>
          <button type="button" role="tab" class="arch-tab" aria-selected="false" data-pack="modular-monolith">
            <span>Modular Monolith</span>
            <span class="arch-tab-count">5 gates</span>
          </button>
          <button type="button" role="tab" class="arch-tab" aria-selected="false" data-pack="vertical-slice">
            <span>Vertical Slice</span>
            <span class="arch-tab-count">4 gates</span>
          </button>
          <button type="button" role="tab" class="arch-tab" aria-selected="false" data-pack="feature-sliced-design">
            <span>Feature-Sliced Design</span>
            <span class="arch-tab-count">4 gates</span>
          </button>
          <button type="button" role="tab" class="arch-tab" aria-selected="false" data-pack="microservices-isolation">
            <span>Microservices DB Guard</span>
            <span class="arch-tab-count">4 gates</span>
          </button>
        </div>

        <div class="workbench-grid">
          <div class="blueprint-surface" aria-live="polite">
            <div class="blueprint-bar">
              <div>
                <h2 id="bp-title" class="panel-title">Clean Architecture (Onion Dependency Rule)</h2>
                <p id="bp-subtitle" class="panel-copy">All source code dependencies point strictly inward toward Domain entities.</p>
              </div>
              <div class="blueprint-legend">
                <code class="legend-tag legend-tag--allow">Allowed</code>
                <code class="legend-tag legend-tag--block">Blocked by gate</code>
              </div>
            </div>

            <div id="topology-stage" class="topology-stage">
              <div class="topo-layer">
                <span class="topo-layer-name">Presentation &amp; Delivery (API / UI / CLI)</span>
                <span class="topo-layer-paths">src/Api/**, src/Web/**</span>
              </div>
              <div class="topo-layer">
                <span class="topo-layer-name">Infrastructure &amp; Persistence (ORM / HTTP / Queue)</span>
                <span class="topo-layer-paths">src/Infrastructure/**, src/Persistence/**</span>
              </div>
              <div class="topo-layer">
                <span class="topo-layer-name">Application Use Cases (Commands / Queries / Ports)</span>
                <span class="topo-layer-paths">src/Application/**, src/UseCases/**</span>
              </div>
              <div class="topo-layer topo-layer--core">
                <span class="topo-layer-name">Domain Core (Entities / Value Objects / Policies)</span>
                <span class="topo-layer-paths">src/Domain/**, src/Core/** (0 outward deps)</span>
              </div>

              <div class="topo-connectors">
                <div class="edge-rule edge-rule--allow">
                  <span>Presentation to Application</span>
                  <code class="edge-rule-code">Allowed</code>
                </div>
                <div class="edge-rule edge-rule--allow">
                  <span>Infrastructure to Application &amp; Domain</span>
                  <code class="edge-rule-code">Allowed</code>
                </div>
                <a href="#drawer-0" class="edge-rule edge-rule--block" data-open-drawer="drawer-0">
                  <span>Domain to Infrastructure or Web</span>
                  <code class="edge-rule-code">sig-ca-b-001</code>
                </a>
                <a href="#drawer-2" class="edge-rule edge-rule--block" data-open-drawer="drawer-2">
                  <span>Controller direct to DbContext / SQL</span>
                  <code class="edge-rule-code">sig-ca-b-003</code>
                </a>
              </div>
            </div>

            <div id="bp-note" class="tradeoff-note">
              <strong>Why AST + SQL graph beats import linters:</strong> import linters only check file imports. CodeExplorer catches transitive call chains, DI interface resolutions, and raw SQL / ORM table accesses crossing layer boundaries.
            </div>
          </div>

          <div class="pack-console">
            <div>
              <div class="panel-head">
                <h3 class="panel-title">Install &amp; adapt gate pack</h3>
                <code id="pack-slug-badge" class="badge badge--accent">pack: clean-architecture</code>
              </div>
              <p class="panel-copy">
                Choose your language stack to tailor path conventions in the generated YAML rules:
              </p>
            </div>

            <div class="stack-strip" role="group" aria-label="Language stack preset">
              <button type="button" class="stack-btn" aria-pressed="true" data-stack="agnostic">agnostic</button>
              <button type="button" class="stack-btn" aria-pressed="false" data-stack="dotnet">dotnet</button>
              <button type="button" class="stack-btn" aria-pressed="false" data-stack="typescript">typescript</button>
              <button type="button" class="stack-btn" aria-pressed="false" data-stack="go">go</button>
              <button type="button" class="stack-btn" aria-pressed="false" data-stack="python">python</button>
              <button type="button" class="stack-btn" aria-pressed="false" data-stack="java">java</button>
            </div>

            <ul id="pack-kv" class="kv-list">
              <li class="kv-row">
                <span class="kv-label">Best fit</span>
                <span class="kv-val">Complex domain rules, long-lived backends</span>
              </li>
              <li class="kv-row">
                <span class="kv-label">Avoid when</span>
                <span class="kv-val">Thin CRUD microservices or prototypes</span>
              </li>
              <li class="kv-row">
                <span class="kv-label">Graph layers used</span>
                <span class="kv-val">L2 Project + L3 Call/Type + L4 SQL/ORM</span>
              </li>
              <li class="kv-row">
                <span class="kv-label">Legacy repo onboarding</span>
                <span class="kv-val">SHA-256 ratchet (0 Day-1 rewrites)</span>
              </li>
            </ul>

            <div class="cli-install-box">
              <code id="cli-cmd" class="cli-install-cmd">ce gate check --scan</code>
              <button type="button" id="copy-cli-btn" class="btn">Copy CLI</button>
            </div>

            <div class="pack-actions">
              <button type="button" id="download-pack-btn" class="btn btn--primary">Download .yaml Pack</button>
              <button type="button" id="copy-prompt-btn" class="btn">Copy AI Repo-Adapt Prompt</button>
            </div>
          </div>
        </div>
      </div>
    </section>

    <section id="invariants" class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 id="invariants-heading" class="band-title">1. Included Semantic Invariant Gates: Clean Architecture.</h2>
          <p class="band-lede">
            Every rule below is a zero-match Cypher query evaluated locally in milliseconds via <code>ce gate check</code> or MCP <code>check_semantic_gates</code> with zero LLM token cost.
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Included semantic gates">
          <div class="table-caption-bar">
            <span id="table-pack-caption">Pack: clean-architecture (5 executable invariants)</span>
            <span id="table-stack-caption" class="measured">Stack preset: agnostic</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Gate ID &amp; Name</th>
                <th>FOIM Coordinates</th>
                <th>Forbidden Graph Pattern</th>
                <th>Severity</th>
              </tr>
            </thead>
            <tbody id="gates-tbody">
              <tr>
                <td><code>SIG-CA-B-001</code><br><strong>Domain Core Purity</strong></td>
                <td>Module x Boundaries</td>
                <td><code>(Domain)-[:DEPENDS_ON|CALLS]-&gt;(Application|Infrastructure|Presentation)</code></td>
                <td class="cell-num"><code class="badge badge--bad">Error</code></td>
              </tr>
              <tr>
                <td><code>SIG-CA-B-002</code><br><strong>Application Layer Isolation</strong></td>
                <td>Module x Boundaries</td>
                <td><code>(Application)-[:DEPENDS_ON|CALLS]-&gt;(Infrastructure|Presentation)</code></td>
                <td class="cell-num"><code class="badge badge--bad">Error</code></td>
              </tr>
              <tr>
                <td><code>SIG-CA-B-003</code><br><strong>No Delivery-to-Database Bypass</strong></td>
                <td>Method x Boundaries</td>
                <td><code>(Endpoint|Controller)-[:CALLS|READS_FROM|WRITES_TO]-&gt;(Query|Table)</code></td>
                <td class="cell-num"><code class="badge badge--bad">Error</code></td>
              </tr>
              <tr>
                <td><code>SIG-CA-C-004</code><br><strong>Persistence-Ignorant Domain Entities</strong></td>
                <td>Class x Contract</td>
                <td><code>(Type {layer:'Domain'}) with ORM / HTTP / framework attributes</code></td>
                <td class="cell-num"><code class="badge badge--accent">Warning</code></td>
              </tr>
              <tr>
                <td><code>SIG-CA-B-005</code><br><strong>Acyclic Project &amp; Module Graph</strong></td>
                <td>Module x Boundaries</td>
                <td><code>(p1:Project)-[:DEPENDS_ON]-&gt;(p2:Project)-[:DEPENDS_ON]-&gt;(p1)</code></td>
                <td class="cell-num"><code class="badge badge--bad">Error</code></td>
              </tr>
            </tbody>
          </table>
        </div>

        <div id="yaml-drawers" class="prompt-stack">
          <div class="prompt-stack-head">
            <h3 class="prompt-stack-title">Inspect executable YAML &amp; Cypher definitions</h3>
            <span class="prompt-stack-note">Drop directly into <code>.ce/gates/</code> or adapt paths with your AI agent</span>
          </div>

          <details id="drawer-0" class="prompt-drawer" open>
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge badge--bad">SIG-CA-B-001</code>
                <span>Domain Core Purity (Cypher YAML)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block">id: SIG-CA-B-001
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
severity: Error
name: Domain Core Purity
description: Domain types and functions must never call or depend on Application, Infrastructure, or Presentation layers.
target: "{dst.name}"
message: "Domain symbol '{src.name}' calls outer-layer symbol '{dst.name}'"
query: &gt;-
  MATCH (src:Function)-[:CALLS]-&gt;(dst:Function)
  WHERE (src.file_path CONTAINS '/Domain/' OR src.file_path CONTAINS '/Core/')
    AND (dst.file_path CONTAINS '/Infrastructure/' OR dst.file_path CONTAINS '/Application/' OR dst.file_path CONTAINS '/Api/' OR dst.file_path CONTAINS '/Web/')
  RETURN src, dst</pre>
            </div>
          </details>

          <details id="drawer-1" class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge badge--bad">SIG-CA-B-002</code>
                <span>Application Layer Isolation (Cypher YAML)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block">id: SIG-CA-B-002
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
severity: Error
name: Application Layer Isolation
description: Application use cases define ports and orchestrate Domain logic without importing concrete Infrastructure or Delivery adapters.
target: "{dst.name}"
message: "Application use case '{src.name}' depends directly on adapter '{dst.name}'"
query: &gt;-
  MATCH (src:Function)-[:CALLS]-&gt;(dst:Function)
  WHERE (src.file_path CONTAINS '/Application/' OR src.file_path CONTAINS '/UseCases/')
    AND (dst.file_path CONTAINS '/Infrastructure/' OR dst.file_path CONTAINS '/Persistence/' OR dst.file_path CONTAINS '/Api/')
  RETURN src, dst</pre>
            </div>
          </details>

          <details id="drawer-2" class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge badge--bad">SIG-CA-B-003</code>
                <span>No Delivery-to-Database Bypass (Cypher YAML)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block">id: SIG-CA-B-003
category: Architectural
platform: agnostic
scope: Method
dimension: Boundaries
severity: Error
name: No Delivery-to-Database Bypass
description: HTTP controllers, GraphQL resolvers, and CLI handlers must dispatch through Application use cases rather than issuing SQL or ORM queries directly.
target: "{q.name}"
message: "Delivery handler '{fn.name}' executes database query '{q.name}' directly, bypassing Application layer"
query: &gt;-
  MATCH (q:Query)-[:ACCESSED_BY]-&gt;(fn:Function)
  WHERE fn.file_path CONTAINS '/Controllers/' OR fn.file_path CONTAINS '/Api/' OR fn.file_path CONTAINS '/Resolvers/'
  RETURN fn, q</pre>
            </div>
          </details>
        </div>
      </div>
    </section>

    <section id="catalog" class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. Complete architecture encyclopedia catalog.</h2>
          <p class="band-lede">
            Compare architectural styles by structural trade-offs and the graph-level invariants that keep AI agents from eroding them over time.
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Architecture encyclopedia catalog">
          <div class="table-caption-bar">
            <span>6 Canonical Architecture Packs (26 Semantic Invariant Gates)</span>
            <span class="measured">Agnostic + .NET, TS, Go, Python, Java, Rust, PHP, Perl</span>
          </div>
          <table class="bench-table catalog-table">
            <thead>
              <tr>
                <th>Architecture Style</th>
                <th>Core Structural Principle</th>
                <th>What Graph SIG Catches Beyond Import Linters</th>
                <th>Gates</th>
                <th>Action</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong>Clean Architecture</strong><br><span class="tone-muted">clean-architecture</span></td>
                <td>Concentric onion rings where Domain and Application own interfaces and Infrastructure implements adapters.</td>
                <td>Catches Controllers issuing SQL/ORM queries and Domain methods calling outward concrete implementations.</td>
                <td class="cell-num">5&nbsp;gates</td>
                <td><button type="button" class="btn" data-select-pack="clean-architecture">Load Pack</button></td>
              </tr>
              <tr>
                <td><strong>Hexagonal</strong><br><span class="tone-muted">hexagonal</span></td>
                <td>Strict separation between Application Core, Driving (inbound) adapters, and Driven (outbound) adapters.</td>
                <td>Prevents inbound HTTP/gRPC adapters from calling outbound DB/queue adapters directly without a Port interface.</td>
                <td class="cell-num">4&nbsp;gates</td>
                <td><button type="button" class="btn" data-select-pack="hexagonal">Load Pack</button></td>
              </tr>
              <tr>
                <td><strong>Modular Monolith</strong><br><span class="tone-muted">modular-monolith</span></td>
                <td>Autonomous vertical business modules inside a single deployment unit communicating only via public facades.</td>
                <td>Blocks cross-module internal class calls and cross-module SQL writes/joins into another module&rsquo;s owned tables.</td>
                <td class="cell-num">5&nbsp;gates</td>
                <td><button type="button" class="btn" data-select-pack="modular-monolith">Load Pack</button></td>
              </tr>
              <tr>
                <td><strong>Vertical Slice</strong><br><span class="tone-muted">vertical-slice</span></td>
                <td>Each feature slice encapsulates its own request, handler, validation, and data access with zero sibling coupling.</td>
                <td>Detects hidden lateral calls between sibling feature slices (<code>Features/Orders</code> calling <code>Features/Billing</code>).</td>
                <td class="cell-num">4&nbsp;gates</td>
                <td><button type="button" class="btn" data-select-pack="vertical-slice">Load Pack</button></td>
              </tr>
              <tr>
                <td><strong>Feature-Sliced Design</strong><br><span class="tone-muted">feature-sliced-design</span></td>
                <td>Unidirectional frontend hierarchy: <code>app</code> to <code>pages</code> to <code>widgets</code> to <code>features</code> to <code>entities</code> to <code>shared</code>.</td>
                <td>Enforces strict downward imports, public <code>index.ts</code> slice APIs, and zero cross-feature upward leaks.</td>
                <td class="cell-num">4&nbsp;gates</td>
                <td><button type="button" class="btn" data-select-pack="feature-sliced-design">Load Pack</button></td>
              </tr>
              <tr>
                <td><strong>Microservices DB Isolation</strong><br><span class="tone-muted">microservices-isolation</span></td>
                <td>Database-per-service ownership where cross-service state changes flow strictly over APIs or async topics.</td>
                <td>Traces L4 SQL/ORM <code>Table</code> lineage across services to block shared-database coupling and synchronous fan-out chains.</td>
                <td class="cell-num">4&nbsp;gates</td>
                <td><button type="button" class="btn" data-select-pack="microservices-isolation">Load Pack</button></td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section id="onboarding" class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">3. Adopt any pack on a legacy codebase in 30 seconds.</h2>
          <p class="band-lede">
            You do not need a greenfield repository to enforce strict architecture. SHA-256 baseline ratcheting freezes existing technical debt so CI passes immediately while blocking every new violation.
          </p>
        </div>

        <div class="panels panels--3">
          <div class="panel">
            <span class="reading tone-accent">Step 01</span>
            <h3 class="panel-title">Install or download pack</h3>
            <p class="panel-copy">Drop the selected <code>.yaml</code> gate pack into <code>.ce/gates/</code> or ask your MCP coding agent to map its layer paths onto your actual workspace folders.</p>
            <code class="panel-code">.ce/gates/*.yaml</code>
          </div>
          <div class="panel">
            <span class="reading tone-cool">Step 02</span>
            <h3 class="panel-title">Freeze legacy baseline</h3>
            <p class="panel-copy">Run ratchet initialization once. Existing violations are hashed by symbol identity rather than line numbers, so unrelated edits never cause false alarms.</p>
            <code class="panel-code">ce gate ratchet --update</code>
          </div>
          <div class="panel">
            <span class="reading tone-ok">Step 03</span>
            <h3 class="panel-title">Enforce on every edit</h3>
            <p class="panel-copy">Pre-commit hooks, CI pipelines, and AI agents via <code>check_semantic_gates</code> verify all rules in milliseconds with zero LLM tokens.</p>
            <code class="panel-code">ce gate check (Exit 0 / Exit 1)</code>
          </div>
        </div>
      </div>
    </section>`},"/ontology":{routePath:"/ontology",pageKind:"ontology",title:"CodeExplorer (ce) 5-Layer Graph Ontology & Schema Reference",description:"Interactive 5-layer ontology map of 38 entity kinds, 344 properties, and 56 typed relationships extracted by CodeExplorer across polyglot codebases.",canonical:"https://code-explorer.app/ontology",ogUrl:"https://code-explorer.app/ontology",ogTitle:"CodeExplorer 5-Layer Graph Ontology Reference",ogDescription:"Explore all 38 entity kinds, 344 properties, and 56 typed relationships across 5 architectural layers, with live Cypher queries and URN schemes.",mainHtml:`<section id="explorer" class="ont-hero-stage">
      <div class="wrap">
        <div class="stage-intro">
          <div>
            <h1 class="hero-title">Every fact CodeExplorer extracts.</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Inspect 38 entity kinds, 344 properties, and 56 relationships across 5 layers.
            </p>
            <div class="hero-controls">
              <a href="#swimlanes" class="btn btn--primary">Explore Ontology</a>
              <a href="#relationships" class="btn">Relationship Catalog</a>
            </div>
          </div>
        </div>

        <div id="swimlanes" class="ont-workbench">
          <div id="ont-graph-panel" class="ont-graph-panel" data-slot="ontology-workbench">
            <div class="ont-graph-bar">
              <div class="ont-bar-left">
                <div class="ont-mode-group" role="group" aria-label="Ontology visualization mode">
                  <button type="button" class="ont-mode-btn" data-mode="graph" aria-pressed="true">Graph</button>
                  <button type="button" class="ont-mode-btn" data-mode="layers" aria-pressed="false">5 Layers</button>
                </div>
                <input
                  type="search"
                  id="ont-search"
                  class="ont-search-input"
                  aria-label="Filter ontology entities, properties, or relationships"
                  placeholder="Filter entities, properties, or edges..."
                >
              </div>
              <div class="ont-graph-actions">
                <div id="ont-graph-zoom-group" class="ont-graph-zoom-group">
                  <button type="button" id="graph-show-all" class="ont-graph-btn ont-graph-btn--accent" hidden>Show All</button>
                  <label class="ont-air-control" title="Regulate elastic spacing (air) between nodes">
                    <span class="ont-air-label">Air</span>
                    <input type="range" id="graph-air-slider" min="0.1" max="2.4" step="0.1" value="1.0" aria-label="Node spacing factor">
                    <code id="graph-air-val" class="ont-air-val">1.0x</code>
                  </label>
                  <label class="ont-air-control" title="Scale repulsion and spring distance by node edge degree (ForceAtlas2 hub factor)">
                    <span class="ont-air-label">Hub</span>
                    <input type="range" id="graph-hub-slider" min="0.0" max="5.0" step="0.1" value="1.0" aria-label="Degree repulsion factor">
                    <code id="graph-hub-val" class="ont-air-val">1.0x</code>
                  </label>
                  <button type="button" id="graph-freeze" class="ont-graph-btn" aria-pressed="false" title="Freeze or resume elastic physics">Freeze</button>
                  <button type="button" id="graph-zoom-out" class="ont-graph-btn" aria-label="Zoom out">&minus;</button>
                  <button type="button" id="graph-zoom-in" class="ont-graph-btn" aria-label="Zoom in">+</button>
                  <button type="button" id="graph-zoom-fit" class="ont-graph-btn">Fit</button>
                </div>
                <button type="button" id="graph-fullscreen" class="ont-graph-btn" aria-pressed="false" title="Expand within window (Esc)">Expand</button>
              </div>
            </div>

            <div class="ont-stage-body">
              <div id="ont-filter-overlay" class="ont-filter-overlay" aria-label="Layer, inheritance, and relationship filters">
                <div class="ont-filter-row">
                  <div class="ont-layer-group" role="group" aria-label="Ontology layer filters">
              <button type="button" class="ont-layer-btn" data-layer="5" aria-pressed="true" title="Layer 5: Logical Structure: Business domains, bounded contexts, and strategic cross-context boundaries grouping modules, data stores, and domain types.">
                <code class="ont-layer-btn-tag">L5</code>
                <span>Logical</span>
              </button>
              <button type="button" class="ont-layer-btn" data-layer="4" aria-pressed="true" title="Layer 4: Semantic Structure: Runtime workloads, API &amp; broker contracts, databases, SQL queries, tables, and external or cloud dependencies.">
                <code class="ont-layer-btn-tag">L4</code>
                <span>Semantic</span>
              </button>
              <button type="button" class="ont-layer-btn" data-layer="3" aria-pressed="true" title="Layer 3: Syntax Structure: Language-agnostic AST declarations, call graph, semantic parameters, sliced call arguments, literals, and catch blocks.">
                <code class="ont-layer-btn-tag">L3</code>
                <span>Syntax</span>
              </button>
              <button type="button" class="ont-layer-btn" data-layer="2" aria-pressed="true" title="Layer 2: Project Structure: Compilation units, solution projects, external package dependencies, and executable entry points.">
                <code class="ont-layer-btn-tag">L2</code>
                <span>Boundaries</span>
              </button>
              <button type="button" class="ont-layer-btn" data-layer="1" aria-pressed="true" title="Layer 1: File Structure: Workspace folders, source files, and repository Git metadata.">
                <code class="ont-layer-btn-tag">L1</code>
                <span>Physical</span>
              </button>
                  </div>
                  <div class="ont-cat-group" role="group" aria-label="Relationship category filters">
                  <button type="button" class="ont-cat-btn" data-cat="control_flow" aria-pressed="true" title="Control &amp; Call Flow: Direct calls, endpoint triggers, entrypoints, and cross-service RPC/HTTP invocations.">
                    <span class="ont-dot ont-dot--control_flow"></span>
                    <span>Control</span>
                  </button>
                  <button type="button" class="ont-cat-btn" data-cat="data_flow" aria-pressed="true" title="Data, SQL &amp; Messaging: Parameter-to-argument slicing, SQL table reads/writes, database access, and broker pub/sub.">
                    <span class="ont-dot ont-dot--data_flow"></span>
                    <span>Data &amp; SQL</span>
                  </button>
                  <button type="button" class="ont-cat-btn" data-cat="type_dependency" aria-pressed="true" title="Types, Packages &amp; Cloud: Inheritance, type usage, project/package dependencies, test coverage, and cloud bindings.">
                    <span class="ont-dot ont-dot--type_dependency"></span>
                    <span>Types &amp; Cloud</span>
                  </button>
                  <button type="button" class="ont-cat-btn" data-cat="structural" aria-pressed="true" title="Containment &amp; Location: Physical file declarations, folder hierarchy, and resource ownership.">
                    <span class="ont-dot ont-dot--structural"></span>
                    <span>Containment</span>
                  </button>
                  </div>
                </div>
                <div id="ont-capsule-group" class="ont-capsule-group" role="group" aria-label="Inheritance hierarchy toggles">
                  <button type="button" class="ont-capsule-btn" data-hierarchy="Module" aria-pressed="true" title="Toggle :Module inheritance hierarchy (3 direct subtypes)">
                    <code class="ont-layer-btn-tag">Extends</code>
                    <span>:Module</span>
                  </button>
                  <button type="button" class="ont-capsule-btn" data-hierarchy="Workload" aria-pressed="true" title="Toggle :Workload inheritance hierarchy (4 direct subtypes)">
                    <code class="ont-layer-btn-tag">Extends</code>
                    <span>:Workload</span>
                  </button>
                </div>
              </div>

              <div id="ont-canvas-frame" class="ont-canvas-frame">
                <canvas id="ont-graph-canvas" class="ont-graph-canvas" role="img" aria-label="Interactive ontology entity relationship graph"></canvas>
              </div>

              <div id="ont-swimlanes" class="ont-swimlanes" hidden>
                <div id="ont-focus-strip" class="ont-focus-strip">
                  <div class="ont-focus-bar">
                    <h2 id="ont-focus-label" class="ont-focus-label">Active connections for :Endpoint</h2>
                    <span id="ont-focus-count" class="ont-layer-count">16 active links</span>
                  </div>
                  <div id="ont-focus-links" class="ont-focus-links">
                <button type="button" class="ont-focus-chip ont-focus-chip--control_flow" data-select-kind="Function"><code>out: CALLS :Function</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--control_flow" data-select-kind="Function"><code>out: EXPOSED_BY :Function</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--control_flow" data-select-kind="Type"><code>out: EXPOSED_BY :Type</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--control_flow" data-select-kind="Policy"><code>out: GUARDED_BY :Policy</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--control_flow" data-select-kind="Function"><code>out: TRIGGERS :Function</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--data_flow" data-select-kind="Database"><code>out: ATTRIBUTED_TO :Database</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--data_flow" data-select-kind="ExternalService"><code>out: ATTRIBUTED_TO :ExternalService</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--data_flow" data-select-kind="Query"><code>out: ATTRIBUTED_TO :Query</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--data_flow" data-select-kind="CallLiteral"><code>out: PASSES_LITERAL :CallLiteral</code></button>
                <button type="button" class="ont-focus-chip ont-focus-chip--data_flow" data-select-kind="Topic"><code>out: SUBSCRIBES_TO :Topic</code></button>
                  </div>
                </div>

              <div class="ont-layer" data-layer-id="5">
                <div class="ont-layer-bar">
                  <h3 class="ont-layer-title">Layer 5: Logical Structure</h3>
                  <code class="ont-layer-pill ont-layer-pill--l5">2 kinds</code>
                </div>
                <p class="ont-layer-sub">Business domains, bounded contexts, and strategic cross-context boundaries grouping modules, data stores, and domain types.</p>
                <div class="ont-node-grid">
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Domain" title="Domains: Represents a high-level business domain (e.g. Core, Supporting, Generic, Shared) containing one or more bounded contexts in Level 5 (Logical Structure)." aria-selected="false">
                    <code class="ont-node-kind">:Domain</code>
                    <span class="ont-node-stats">5p / 3e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="BoundedContext" title="Bounded Contexts: Represents a DDD Bounded Context in Level 5 (Logical Structure) that encapsulates semantic workloads, data stores, topics, and domain types." aria-selected="false">
                    <code class="ont-node-kind">:BoundedContext</code>
                    <span class="ont-node-stats">6p / 8e</span>
                  </button>
                </div>
              </div>

              <div class="ont-layer" data-layer-id="4">
                <div class="ont-layer-bar">
                  <h3 class="ont-layer-title">Layer 4: Semantic Architecture</h3>
                  <code class="ont-layer-pill ont-layer-pill--l4">23 kinds</code>
                </div>
                <p class="ont-layer-sub">Runtime workloads, API &amp; broker contracts, databases, SQL queries, tables, and external or cloud dependencies.</p>
                <div class="ont-node-grid">
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Module" title="Software Modules: Abstract base software module encompassing executable workloads, shared libraries, and automated test suites." aria-selected="false">
                    <code class="ont-node-kind">:Module</code>
                    <span class="ont-node-stats">5p / 11e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Workload" title="Runtime Workloads: Abstract executable runtime workload encompassing backend services, client applications, background workers, and CLI tools." aria-selected="false">
                    <code class="ont-node-kind">:Workload</code>
                    <span class="ont-node-stats">5p / 21e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="App" title="Applications: Represents a single-page application, web frontend, mobile client, or desktop app (e.g. React, Next.js, Vue, Angular, Electron)." aria-selected="false">
                    <code class="ont-node-kind">:App</code>
                    <span class="ont-node-stats">5p / 21e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--control_flow" data-kind="Service" title="Services: Represents an executable backend service, microservice, or API daemon (e.g. ASP.NET Core Web API, NestJS, Express, Go HTTP server)." aria-selected="false">
                    <code class="ont-node-kind">:Service</code>
                    <span class="ont-node-stats">5p / 24e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Worker" title="Workers: Represents a background job processor, queue consumer, or scheduled task (e.g. Hangfire, Celery, Worker Service)." aria-selected="false">
                    <code class="ont-node-kind">:Worker</code>
                    <span class="ont-node-stats">5p / 22e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="CliTool" title="CLI Tools: Represents a command-line tool, developer script, or administrative CLI utility." aria-selected="false">
                    <code class="ont-node-kind">:CliTool</code>
                    <span class="ont-node-stats">5p / 21e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Library" title="Libraries &amp; SDKs: Represents a shared library, utility module, DTO package, or domain contract reused across services." aria-selected="false">
                    <code class="ont-node-kind">:Library</code>
                    <span class="ont-node-stats">5p / 12e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="TestSuite" title="Test Suites: Represents an automated test project, runner suite, or test module (e.g. NUnit/xUnit test project, Jest test suite, pytest suite)." aria-selected="false">
                    <code class="ont-node-kind">:TestSuite</code>
                    <span class="ont-node-stats">5p / 12e</span>
                  </button>
                  <button type="button" class="ont-node-btn" data-kind="Endpoint" title="API &amp; Message Endpoints (REST, gRPC, WS, MSG): Represents an exposed external API or message contract endpoint (REST, gRPC, GraphQL, WebSocket, WCF, or Broker Consumer)." aria-selected="true">
                    <code class="ont-node-kind">:Endpoint</code>
                    <span class="ont-node-stats">22p / 16e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--data_flow" data-kind="Topic" title="Message Topics &amp; Queues: Represents a message queue, event exchange, or topic boundary." aria-selected="false">
                    <code class="ont-node-kind">:Topic</code>
                    <span class="ont-node-stats">12p / 11e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--data_flow" data-kind="ExternalService" title="External Services &amp; Resources: Represents an external API, managed cloud resource, or remote service dependency outside the workspace (REST, gRPC, GraphQL, S3, Stripe, Auth0)." aria-selected="false">
                    <code class="ont-node-kind">:ExternalService</code>
                    <span class="ont-node-stats">18p / 13e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Message" title="CQRS &amp; Domain Messages: Represents a CQRS or application message contract (Query, Command, or Domain/Integration Event) handled via a mediator, bus, or domain dispatcher." aria-selected="false">
                    <code class="ont-node-kind">:Message</code>
                    <span class="ont-node-stats">6p / 8e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Cloud" title="Cloud Platforms &amp; Vendors: Represents a cloud platform, managed infrastructure provider, or SaaS vendor hosting external services, databases, brokers, or workloads (e.g. AWS, GCP, Azure, Cloudflare, Stripe, Supabase)." aria-selected="false">
                    <code class="ont-node-kind">:Cloud</code>
                    <span class="ont-node-stats">5p / 6e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--control_flow" data-kind="Policy" title="Authorization Policies &amp; Guards: Represents an authentication, role, permission, guard, or explicit public-access security policy protecting endpoints and CQRS messages." aria-selected="false">
                    <code class="ont-node-kind">:Policy</code>
                    <span class="ont-node-stats">7p / 6e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="CloudResource" title="Cloud Resources: Represents a provisioned or referenced cloud infrastructure resource (e.g. RDS instance, SQS queue, S3 bucket, VPC, IAM role, KMS key, Kubernetes workload) hosted in a Cloud platform." aria-selected="false">
                    <code class="ont-node-kind">:CloudResource</code>
                    <span class="ont-node-stats">11p / 13e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Job" title="Scheduled Jobs &amp; Workflows: Represents a scheduled cron task, recurring background worker, queued job, or durable workflow/activity." aria-selected="false">
                    <code class="ont-node-kind">:Job</code>
                    <span class="ont-node-stats">8p / 4e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--data_flow" data-kind="Database" title="Databases &amp; Storage: Represents a database server instance or catalog configured by a workload and containing one or more DbSchema namespaces." aria-selected="false">
                    <code class="ont-node-kind">:Database</code>
                    <span class="ont-node-stats">17p / 9e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="DbSchema" title="Database Schemas: Represents a logical or physical schema namespace within a database catalog owning tables, views, and stored procedures (e.g. public, dbo, billing, main)." aria-selected="false">
                    <code class="ont-node-kind">:DbSchema</code>
                    <span class="ont-node-stats">5p / 4e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Table" title="Tables &amp; Views: Represents a physical database table." aria-selected="false">
                    <code class="ont-node-kind">:Table</code>
                    <span class="ont-node-stats">10p / 18e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Procedure" title="Stored Procedures: Represents a stored procedure in a database." aria-selected="false">
                    <code class="ont-node-kind">:Procedure</code>
                    <span class="ont-node-stats">5p / 9e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Cache" title="Caches &amp; Regions: Represents an in-memory, distributed, or HTTP cache region/key with distinct read, write, and invalidation semantics." aria-selected="false">
                    <code class="ont-node-kind">:Cache</code>
                    <span class="ont-node-stats">7p / 6e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Transaction" title="Transaction Boundaries: Represents an explicit, declarative, ambient, or pipeline-behavior database transaction boundary." aria-selected="false">
                    <code class="ont-node-kind">:Transaction</code>
                    <span class="ont-node-stats">8p / 4e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--data_flow" data-kind="Query" title="SQL Queries: Represents a SQL query." aria-selected="false">
                    <code class="ont-node-kind">:Query</code>
                    <span class="ont-node-stats">9p / 10e</span>
                  </button>
                </div>
              </div>

              <div class="ont-layer" data-layer-id="3">
                <div class="ont-layer-bar">
                  <h3 class="ont-layer-title">Layer 3: Syntactic UAST &amp; Dataflow</h3>
                  <code class="ont-layer-pill ont-layer-pill--l3">7 kinds</code>
                </div>
                <p class="ont-layer-sub">Language-agnostic AST declarations, call graph, semantic parameters, sliced call arguments, literals, and catch blocks.</p>
                <div class="ont-node-grid">
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--control_flow" data-kind="Type" title="Types (Classes, Interfaces): Represents a type declaration (Class, Interface, Struct, Record, Enum, or Union type)." aria-selected="false">
                    <code class="ont-node-kind">:Type</code>
                    <span class="ont-node-stats">15p / 29e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--control_flow" data-kind="Function" title="Functions &amp; Methods: Represents a parsed method, function, subroutine, or procedure." aria-selected="false">
                    <code class="ont-node-kind">:Function</code>
                    <span class="ont-node-stats">31p / 47e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Member" title="Members &amp; Fields: Represents a declared field, property, parameter, or local variable." aria-selected="false">
                    <code class="ont-node-kind">:Member</code>
                    <span class="ont-node-stats">14p / 6e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Parameter" title="Semantic Parameters: Represents a semantically colored function or method parameter that flows into an architectural sink." aria-selected="false">
                    <code class="ont-node-kind">:Parameter</code>
                    <span class="ont-node-stats">11p / 4e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--data_flow" data-kind="CallArgument" title="Semantic Arguments: Represents a semantically colored invocation argument sliced backward to its provenance origin." aria-selected="false">
                    <code class="ont-node-kind">:CallArgument</code>
                    <span class="ont-node-stats">18p / 10e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--data_flow" data-kind="CallLiteral" title="Call Literals: Represents a raw literal argument passed directly into a method or constructor invocation." aria-selected="false">
                    <code class="ont-node-kind">:CallLiteral</code>
                    <span class="ont-node-stats">12p / 4e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--structural" data-kind="Scope" title="Control &amp; Resource Scopes: Represents a lexical, control-flow, or resource-management scope block (try, catch, finally, loop, branch, resource/using/defer, lock, unsafe, task_spawn)." aria-selected="false">
                    <code class="ont-node-kind">:Scope</code>
                    <span class="ont-node-stats">20p / 6e</span>
                  </button>
                </div>
              </div>

              <div class="ont-layer" data-layer-id="2">
                <div class="ont-layer-bar">
                  <h3 class="ont-layer-title">Layer 2: Project &amp; Package Boundaries</h3>
                  <code class="ont-layer-pill ont-layer-pill--l2">3 kinds</code>
                </div>
                <p class="ont-layer-sub">Compilation units, solution projects, external package dependencies, and executable entry points.</p>
                <div class="ont-node-grid">
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--structural" data-kind="Project" title="Projects: Represents a buildable/compilable module or package directory (e.g. C# project, Go module, TS library, Python package)." aria-selected="false">
                    <code class="ont-node-kind">:Project</code>
                    <span class="ont-node-stats">21p / 19e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="EntryPoint" title="Entry Points: Represents the binary, process, or bundle bootstrap entry point of an executable project (e.g. Program.Main, func main, __main__, index.tsx root mount)." aria-selected="false">
                    <code class="ont-node-kind">:EntryPoint</code>
                    <span class="ont-node-stats">8p / 7e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Package" title="Packages &amp; Dependencies: Represents an external dependency package or workspace package referenced or produced by projects." aria-selected="false">
                    <code class="ont-node-kind">:Package</code>
                    <span class="ont-node-stats">8p / 5e</span>
                  </button>
                </div>
              </div>

              <div class="ont-layer" data-layer-id="1">
                <div class="ont-layer-bar">
                  <h3 class="ont-layer-title">Layer 1: Physical File System</h3>
                  <code class="ont-layer-pill ont-layer-pill--l1">3 kinds</code>
                </div>
                <p class="ont-layer-sub">Workspace folders, source files, and repository Git metadata.</p>
                <div class="ont-node-grid">
                  <button type="button" class="ont-node-btn is-neighbor is-neighbor--structural" data-kind="File" title="Files: Represents a source code file containing parsable content." aria-selected="false">
                    <code class="ont-node-kind">:File</code>
                    <span class="ont-node-stats">9p / 24e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="Folder" title="Folders: Represents a directory within the indexed workspace." aria-selected="false">
                    <code class="ont-node-kind">:Folder</code>
                    <span class="ont-node-stats">2p / 5e</span>
                  </button>
                  <button type="button" class="ont-node-btn is-dimmed" data-kind="GitSettings" title="Git Settings: Represents the Git repository configuration settings for the workspace." aria-selected="false">
                    <code class="ont-node-kind">:GitSettings</code>
                    <span class="ont-node-stats">9p / 2e</span>
                  </button>
                </div>
              </div>
              </div>

              <aside id="entity-inspector" class="ont-inspector is-compact" aria-live="polite" hidden>
                <div class="ont-insp-head">
                  <div class="ont-insp-top-bar">
                    <div class="ont-insp-title-row">
                      <h3 id="insp-title" class="ont-insp-title">:Endpoint</h3>
                      <code id="insp-layer-pill" class="ont-layer-pill ont-layer-pill--l4">Layer 4</code>
                      <code id="insp-abstract-pill" class="ont-edge-prop" hidden>abstract</code>
                    </div>
                    <div class="ont-insp-actions">
                      <button type="button" id="insp-toggle-mode-btn" class="ont-insp-action-btn" title="Toggle between compact summary and full node details">Full</button>
                      <button type="button" id="insp-close-btn" class="ont-insp-action-btn ont-insp-close-btn" aria-label="Close entity inspector" title="Close inspector">&times;</button>
                    </div>
                  </div>
                  <div class="ont-insp-meta">
                    <span id="insp-plural" class="ont-layer-sub">API &amp; Message Endpoints (REST, gRPC, WS, MSG)</span>
                  </div>
                  <div id="insp-lineage" class="ont-lineage-wrap" hidden></div>
                  <p id="insp-purpose" class="panel-copy ont-insp-purpose">Represents an exposed external API or message contract endpoint (REST, gRPC, GraphQL, WebSocket, WCF, or Broker Consumer).</p>
                  <div class="ont-urn-strip">
                    <code class="ont-urn-key">urn</code>
                    <code id="insp-urn" class="ont-urn-val">{workspaceId}:ep:{httpMethod}:{routeTemplate}</code>
                  </div>
                </div>

                <div id="insp-compact-body" class="ont-insp-compact-body">
                  <div class="ont-compact-group">
                    <span id="insp-compact-props-label" class="ont-block-label">Properties (22 + 4 base)</span>
                    <div id="insp-compact-props" class="ont-compact-pills"><code class="ont-edge-prop">name: string</code><code class="ont-edge-prop">path: string</code><code class="ont-edge-prop">http_method: string</code><code class="ont-edge-prop">route_template: string</code><code class="ont-edge-prop">protocol: string</code><code class="ont-edge-prop">is_anonymous: boolean</code><code class="ont-edge-prop">+16 more</code></div>
                  </div>
                  <div class="ont-compact-group">
                    <span id="insp-compact-rels-label" class="ont-block-label">Connected entities (14 out, 2 in)</span>
                    <div id="insp-compact-rels" class="ont-compact-pills"><button type="button" class="ont-jump-btn" data-select-kind="Function">:Function</button><button type="button" class="ont-jump-btn" data-select-kind="Type">:Type</button><button type="button" class="ont-jump-btn" data-select-kind="Policy">:Policy</button><button type="button" class="ont-jump-btn" data-select-kind="Database">:Database</button><button type="button" class="ont-jump-btn" data-select-kind="ExternalService">:ExternalService</button><button type="button" class="ont-jump-btn" data-select-kind="Query">:Query</button><code class="ont-edge-prop">+7 more</code></div>
                  </div>
                </div>

                <div id="insp-full-body" class="ont-insp-full-body">
                  <div class="ont-block">
                    <div class="ont-block-bar">
                      <span id="insp-props-heading" class="ont-block-label">Collected properties (22 + 4 base)</span>
                    </div>
                    <div id="insp-props-list" class="ont-props-list">
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">name</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">The endpoint name (e.g. GET /api/orders, MSG:SubmitOrder).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">path</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">The path of the folder or file relative to its parent container.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">http_method</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">The HTTP Verb or contract verb (GET, POST, PUT, DELETE, ALL, MSG, WS, RPC).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">route_template</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">The declared route template or message contract name.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">protocol</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">The contract protocol (REST, gRPC, GraphQL, WS, WCF, MSG, RPC).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">is_anonymous</code>
                  <code class="ont-prop-type">boolean</code>
                </div>
                <span class="ont-prop-desc">Whether endpoint allows unauthenticated anonymous access.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">required_roles</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Comma-separated required roles or permissions.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">policies</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Authorization policies guarding the endpoint.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">request_type</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">The request payload type (e.g. StartRideRequest, CreateOrderDto).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">response_type</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">The response payload type (e.g. RideDto, OrderResponse).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">operation_type</code>
                  <code class="ont-prop-type">enum (OperationType)</code>
                </div>
                <span class="ont-prop-desc">The operation type for GraphQL (Query, Mutation, Subscription) or gRPC (Unary, Streaming).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">file_path</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Workspace-relative source file declaring the endpoint.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">start_line</code>
                  <code class="ont-prop-type">integer</code>
                </div>
                <span class="ont-prop-desc">1-indexed starting line number of the endpoint declaration.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">line</code>
                  <code class="ont-prop-type">integer</code>
                </div>
                <span class="ont-prop-desc">1-indexed source line number of the route or contract mapping.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">operation</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Operation or handler action name associated with this endpoint.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">evidence_kind</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Extraction provenance kind (endpoint, grpc, graphql, ws, consumer).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">graphql_field</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Exposed GraphQL root field name when protocol is GraphQL.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">graphql_sdl</code>
                  <code class="ont-prop-type">boolean</code>
                </div>
                <span class="ont-prop-desc">Indicates whether the endpoint was extracted from a GraphQL SDL schema.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">status_code</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Declared HTTP response status codes (e.g. 200, 201, 404).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">summary</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">OpenAPI / Swagger or docstring endpoint summary.</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">canonical_route</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Normalized canonical route template with typed parameter slots (e.g. /users/{id:uuid}/orders).</span>
              </div>
              <div class="ont-prop-item">
                <div class="ont-prop-top">
                  <code class="ont-prop-name">canonical_shape</code>
                  <code class="ont-prop-type">string</code>
                </div>
                <span class="ont-prop-desc">Structural canonical route shape for O(1) endpoint matching (e.g. /users/{}/orders).</span>
              </div>
                    </div>
                  </div>

                  <div class="ont-block">
                    <div class="ont-block-bar">
                      <span id="insp-rels-heading" class="ont-block-label">Typed relationships (14 out, 2 in)</span>
                    </div>
                    <div id="insp-rels-list" class="ont-rels-list">
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--control_flow">-[:CALLS]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Function">:Function</button>
                </div>
                <span class="ont-prop-desc">Links a calling function to the function it directly invokes.</span>
                <div class="ont-edge-props-row"><code class="ont-edge-prop" title="1-indexed source line of the primary invocation site.">r.line</code><code class="ont-edge-prop" title="Aggregated number of call sites between caller and callee.">r.call_count</code><code class="ont-edge-prop" title="True when invoked inside a for/foreach/while/do loop (N+1 risk signal).">r.in_loop</code><code class="ont-edge-prop" title="Nesting depth of enclosing loops at the call site.">r.loop_depth</code><code class="ont-edge-prop" title="True when guarded by an if/switch/ternary branch.">r.is_conditional</code><code class="ont-edge-prop" title="True when enclosed inside a try/catch block.">r.in_try</code><code class="ont-edge-prop" title="Parameter-to-argument dataflow slot mapping across the call boundary.">r.arg_flow</code></div>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--control_flow">-[:EXPOSED_BY]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Function">:Function</button>
                </div>
                <span class="ont-prop-desc">Links an entrypoint or endpoint to the type or function that exposes it.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--control_flow">-[:EXPOSED_BY]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Type">:Type</button>
                </div>
                <span class="ont-prop-desc">Links an entrypoint or endpoint to the type or function that exposes it.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--control_flow">-[:GUARDED_BY]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Policy">:Policy</button>
                </div>
                <span class="ont-prop-desc">Links an Endpoint or CQRS Message contract to a Layer 4 authorization Policy or Guard.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--control_flow">-[:TRIGGERS]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Function">:Function</button>
                </div>
                <span class="ont-prop-desc">Links an entry point or API endpoint to the handler function it triggers.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--data_flow">-[:ATTRIBUTED_TO]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Database">:Database</button>
                </div>
                <span class="ont-prop-desc">Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain.</span>
                <div class="ont-edge-props-row"><code class="ont-edge-prop" title="Call-chain hop distance from the entrypoint or endpoint to the sink.">r.hops</code><code class="ont-edge-prop" title="Target sink classification (Database, Query, ExternalService, Topic).">r.sink_kind</code></div>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--data_flow">-[:ATTRIBUTED_TO]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="ExternalService">:ExternalService</button>
                </div>
                <span class="ont-prop-desc">Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain.</span>
                <div class="ont-edge-props-row"><code class="ont-edge-prop" title="Call-chain hop distance from the entrypoint or endpoint to the sink.">r.hops</code><code class="ont-edge-prop" title="Target sink classification (Database, Query, ExternalService, Topic).">r.sink_kind</code></div>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--data_flow">-[:ATTRIBUTED_TO]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Query">:Query</button>
                </div>
                <span class="ont-prop-desc">Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain.</span>
                <div class="ont-edge-props-row"><code class="ont-edge-prop" title="Call-chain hop distance from the entrypoint or endpoint to the sink.">r.hops</code><code class="ont-edge-prop" title="Target sink classification (Database, Query, ExternalService, Topic).">r.sink_kind</code></div>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--data_flow">-[:PASSES_LITERAL]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="CallLiteral">:CallLiteral</button>
                </div>
                <span class="ont-prop-desc">Links a calling function or scope to a literal argument passed directly into an invocation.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--data_flow">-[:SUBSCRIBES_TO]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Topic">:Topic</button>
                </div>
                <span class="ont-prop-desc">Links a service or handler function to a message queue or topic it listens to or consumes events from.</span>
                <div class="ont-edge-props-row"><code class="ont-edge-prop" title="Provenance source (http_call, grpc_call, publish, subscribe, config).">r.evidence_kind</code><code class="ont-edge-prop" title="JSON array of underlying call-site or endpoint URNs proving this link.">r.evidence_ids</code><code class="ont-edge-prop" title="Transitive call-chain hop count from workload root.">r.hops</code></div>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--data_flow">-[:TARGETED_BY]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="CallArgument">:CallArgument</button>
                </div>
                <span class="ont-prop-desc">Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it.</span>
                <div class="ont-edge-props-row"><code class="ont-edge-prop" title="1-indexed source line where the value transfer occurs.">r.line</code><code class="ont-edge-prop" title="0-indexed target parameter or argument slot.">r.arg_index</code></div>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--structural">-[:DECLARED_IN]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="File">:File</button>
                </div>
                <span class="ont-prop-desc">Links a syntactic type, function, or member declaration to its physical declaring source file.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--structural">-[:DECLARED_IN]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Project">:Project</button>
                </div>
                <span class="ont-prop-desc">Links a syntactic type, function, or member declaration to its physical declaring source file.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <code class="ont-edge-tag ont-edge-tag--structural">-[:DECLARES]-&gt;</code>
                  <button type="button" class="ont-jump-btn" data-select-kind="Scope">:Scope</button>
                </div>
                <span class="ont-prop-desc">Indicates that a container entity declares a sub-entity.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <button type="button" class="ont-jump-btn" data-select-kind="ExternalService">:ExternalService</button>
                  <code class="ont-edge-tag ont-edge-tag--control_flow">-[:CALLS_ENDPOINT]-&gt;</code>
                </div>
                <span class="ont-prop-desc">Links an external API call to the target HTTP endpoint it invokes.</span>
              </div>
              <div class="ont-rel-row">
                <div class="ont-rel-line">
                  <button type="button" class="ont-jump-btn" data-select-kind="Service">:Service</button>
                  <code class="ont-edge-tag ont-edge-tag--control_flow">-[:EXPOSES]-&gt;</code>
                </div>
                <span class="ont-prop-desc">Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes.</span>
              </div>
                    </div>
                  </div>

                  <div class="ont-block">
                    <div class="ont-block-bar">
                      <span class="ont-block-label">Cypher query</span>
                      <button type="button" id="copy-cypher-btn" class="ont-copy-btn">Copy Query</button>
                    </div>
                    <pre id="insp-cypher" class="ont-cypher-box">MATCH (n:Endpoint)-[:CALLS]-&gt;(t:Function)
RETURN n.name, n.http_method, n.route_template, t.name
LIMIT 25</pre>
                  </div>
                </div>
              </aside>
            </div>

            <div id="ont-graph-foot" class="ont-graph-foot">
              <div class="ont-cluster-legend">
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--logical"></span>Domains</span>
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--workload"></span>Workloads</span>
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--contract"></span>Contracts</span>
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--data"></span>Data &amp; SQL</span>
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--cloud"></span>Cloud</span>
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--syntax"></span>Syntax</span>
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--slicing"></span>Slicing</span>
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--project"></span>Projects</span>
                <span class="ont-cluster-item"><span class="ont-cluster-swatch ont-swatch--physical"></span>Files</span>
              </div>
              <span class="ont-layer-sub">Drag circles to rearrange, scroll to zoom, click entities or inheritance toggles to inspect.</span>
            </div>
          </div>
        </div>
      </div>
    </section>

    <section id="relationships" class="ont-rel-section">
      <div class="wrap">
        <div class="section-head">
          <h2>Typed Relationship Catalog</h2>
          <p class="panel-copy">
            Auto-generated from the canonical ontology schema (<code>proto/ontology-schema.json</code>). Every edge carries source line provenance or transitive call-chain evidence.
          </p>
        </div>

        <div class="ont-rel-cats">
          <div class="ont-rel-cat-block">
            <div class="ont-rel-cat-head">
              <h3>Control &amp; Call Flow</h3>
              <span class="ont-layer-count">18 relationship types</span>
            </div>
            <p class="panel-copy">Direct calls, endpoint triggers, entrypoints, and cross-service RPC/HTTP invocations.</p>
            <div class="table-surface">
              <table class="bench-table catalog-table">
                <thead>
                  <tr>
                    <th scope="col">Relationship</th>
                    <th scope="col">Semantics</th>
                    <th scope="col">Edge Properties</th>
                    <th scope="col">Connected Entities</th>
                  </tr>
                </thead>
                <tbody>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">CALLED_BY</code></td>
                    <td>Links a service, external service, or database to the function that invokes or queries it.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">ExternalService -&gt; Function</code><code class="ont-pair-pill">Service -&gt; Function</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">CALLS</code></td>
                    <td>Links a calling function to the function it directly invokes.</td>
                    <td><code>line</code>, <code>call_count</code>, <code>in_loop</code>, <code>loop_depth</code>, <code>is_conditional</code>, <code>in_try</code>, <code>arg_flow</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Endpoint -&gt; Function</code><code class="ont-pair-pill">Function -&gt; Function</code><code class="ont-pair-pill">Function -&gt; Type</code><code class="ont-pair-pill">Procedure -&gt; Procedure</code><code class="ont-pair-pill">Scope -&gt; Function</code><code class="ont-pair-pill">Type -&gt; Function</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">CALLS_ENDPOINT</code></td>
                    <td>Links an external API call to the target HTTP endpoint it invokes.</td>
                    <td><code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">ExternalService -&gt; Endpoint</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">ENFORCED_BY</code></td>
                    <td>Links a Layer 4 authorization Policy to the guard or middleware function enforcing it.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Policy -&gt; Function</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">EXECUTES_IN_TX</code></td>
                    <td>Links a function to an active Layer 4 database Transaction boundary under which it executes.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Transaction</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">EXPOSED_BY</code></td>
                    <td>Links an entrypoint or endpoint to the type or function that exposes it.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Endpoint -&gt; Function</code><code class="ont-pair-pill">Endpoint -&gt; Type</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">EXPOSES</code></td>
                    <td>Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Service -&gt; Endpoint</code><code class="ont-pair-pill">Workload -&gt; Job</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">GUARDED_BY</code></td>
                    <td>Links an Endpoint or CQRS Message contract to a Layer 4 authorization Policy or Guard.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Endpoint -&gt; Policy</code><code class="ont-pair-pill">Message -&gt; Policy</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">HANDLES_COMMAND</code></td>
                    <td>Links a command handler function to the Layer 4 CQRS Command message contract it executes.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Message</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">HANDLES_EVENT</code></td>
                    <td>Links an event or notification handler function to the Layer 4 Domain or Integration Event message contract it processes.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Message</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">HANDLES_QUERY</code></td>
                    <td>Links a query handler function to the Layer 4 CQRS Query message contract it executes.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Message</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">HAS_ENTRYPOINT</code></td>
                    <td>Links an executable ProjectNode to its binary or process EntryPointNode.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Project -&gt; EntryPoint</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">IMPLEMENTS</code></td>
                    <td>Links a class/struct declaration to the interface it implements.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; EntryPoint</code><code class="ont-pair-pill">Type -&gt; Type</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">INSTANTIATES</code></td>
                    <td>Links a host component to a runtime UI or subsystem component it instantiates.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; EntryPoint</code><code class="ont-pair-pill">Function -&gt; Function</code><code class="ont-pair-pill">Function -&gt; Type</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">SERVICE_CALL</code></td>
                    <td>Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.</td>
                    <td><code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Project -&gt; Project</code><code class="ont-pair-pill">Workload -&gt; ExternalService</code><code class="ont-pair-pill">Workload -&gt; Service</code><code class="ont-pair-pill">Workload -&gt; Workload</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">TRANSITIVELY_CALLS</code></td>
                    <td>Links a downstream sink (query, database, external service, or cloud resource) back to functions that reach it transitively across the call graph.</td>
                    <td><code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">ExternalService -&gt; Function</code><code class="ont-pair-pill">Query -&gt; Function</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">TRIGGERS</code></td>
                    <td>Links an entry point or API endpoint to the handler function it triggers.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Endpoint -&gt; Function</code><code class="ont-pair-pill">EntryPoint -&gt; File</code><code class="ont-pair-pill">Job -&gt; Function</code><code class="ont-pair-pill">Message -&gt; Function</code><code class="ont-pair-pill">Table -&gt; Procedure</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--control_flow">WRAPS</code></td>
                    <td>Links a Layer 4 Transaction boundary to the root function or handler it wraps.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Transaction -&gt; Function</code></div></td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>

          <div class="ont-rel-cat-block">
            <div class="ont-rel-cat-head">
              <h3>Data, SQL &amp; Messaging</h3>
              <span class="ont-layer-count">17 relationship types</span>
            </div>
            <p class="panel-copy">Parameter-to-argument slicing, SQL table reads/writes, database access, and broker pub/sub.</p>
            <div class="table-surface">
              <table class="bench-table catalog-table">
                <thead>
                  <tr>
                    <th scope="col">Relationship</th>
                    <th scope="col">Semantics</th>
                    <th scope="col">Edge Properties</th>
                    <th scope="col">Connected Entities</th>
                  </tr>
                </thead>
                <tbody>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">ACCESSED_BY</code></td>
                    <td>Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it.</td>
                    <td><code>operation</code>, <code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Cache -&gt; Function</code><code class="ont-pair-pill">ExternalService -&gt; Function</code><code class="ont-pair-pill">ExternalService -&gt; Type</code><code class="ont-pair-pill">Member -&gt; Function</code><code class="ont-pair-pill">Procedure -&gt; Function</code><code class="ont-pair-pill">Query -&gt; Function</code> <code class="ont-pair-pill">+4 more</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">ATTRIBUTED_TO</code></td>
                    <td>Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain.</td>
                    <td><code>hops</code>, <code>sink_kind</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Endpoint -&gt; Database</code><code class="ont-pair-pill">Endpoint -&gt; ExternalService</code><code class="ont-pair-pill">Endpoint -&gt; Query</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">FLOWS_TO</code></td>
                    <td>Traces semantic dataflow between call arguments and parameters across intra- and inter-procedural hops.</td>
                    <td><code>line</code>, <code>arg_index</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">CallArgument -&gt; Parameter</code><code class="ont-pair-pill">Parameter -&gt; CallArgument</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">HAS_PARAMETER</code></td>
                    <td>Links a function or method to one of its semantically colored parameters.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Parameter</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">INVALIDATES_CACHE</code></td>
                    <td>Links a function to a Layer 4 Cache region/key it evicts or deletes.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Cache</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">PASSES_ARGUMENT</code></td>
                    <td>Links a calling function or scope to a semantically colored call argument.</td>
                    <td><code>line</code>, <code>arg_index</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; CallArgument</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">PASSES_LITERAL</code></td>
                    <td>Links a calling function or scope to a literal argument passed directly into an invocation.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Endpoint -&gt; CallLiteral</code><code class="ont-pair-pill">Function -&gt; CallLiteral</code><code class="ont-pair-pill">Type -&gt; CallLiteral</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">PUBLISHED_BY</code></td>
                    <td>Links a topic to the function that publishes to it.</td>
                    <td><code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Topic -&gt; Function</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">PUBLISHES_TO</code></td>
                    <td>Links a service or function to a message queue or topic it publishes messages or events to.</td>
                    <td><code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Workload -&gt; Topic</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">READS_CACHE</code></td>
                    <td>Links a function to a Layer 4 Cache region/key it reads from.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Cache</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">READS_FROM</code></td>
                    <td>Links a query or workload to the table or cloud resource it reads from.</td>
                    <td><code>operation</code>, <code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Procedure -&gt; Table</code><code class="ont-pair-pill">Query -&gt; Table</code><code class="ont-pair-pill">Table -&gt; Table</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">SUBSCRIBED_BY</code></td>
                    <td>Links a topic to the function that subscribes to it.</td>
                    <td><code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Topic -&gt; Function</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">SUBSCRIBES_TO</code></td>
                    <td>Links a service or handler function to a message queue or topic it listens to or consumes events from.</td>
                    <td><code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Endpoint -&gt; Topic</code><code class="ont-pair-pill">Worker -&gt; Topic</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">TARGETED_BY</code></td>
                    <td>Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it.</td>
                    <td><code>line</code>, <code>arg_index</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Database -&gt; CallArgument</code><code class="ont-pair-pill">Endpoint -&gt; CallArgument</code><code class="ont-pair-pill">ExternalService -&gt; CallArgument</code><code class="ont-pair-pill">Procedure -&gt; CallArgument</code><code class="ont-pair-pill">Table -&gt; CallArgument</code><code class="ont-pair-pill">Topic -&gt; CallArgument</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">USES_DB</code></td>
                    <td>Links a project to a database catalog or instance it utilizes.</td>
                    <td><code>operation</code>, <code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Workload -&gt; Database</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">WRITES_CACHE</code></td>
                    <td>Links a function to a Layer 4 Cache region/key it populates or updates.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Cache</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--data_flow">WRITES_TO</code></td>
                    <td>Links a query or workload to the table or cloud resource it writes to.</td>
                    <td><code>operation</code>, <code>evidence_kind</code>, <code>evidence_ids</code>, <code>hops</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Procedure -&gt; Table</code><code class="ont-pair-pill">Query -&gt; Table</code></div></td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>

          <div class="ont-rel-cat-block">
            <div class="ont-rel-cat-head">
              <h3>Types, Packages &amp; Cloud</h3>
              <span class="ont-layer-count">12 relationship types</span>
            </div>
            <p class="panel-copy">Inheritance, type usage, project/package dependencies, test coverage, and cloud bindings.</p>
            <div class="table-surface">
              <table class="bench-table catalog-table">
                <thead>
                  <tr>
                    <th scope="col">Relationship</th>
                    <th scope="col">Semantics</th>
                    <th scope="col">Edge Properties</th>
                    <th scope="col">Connected Entities</th>
                  </tr>
                </thead>
                <tbody>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">DEPENDS_ON</code></td>
                    <td>Represents a dependency relationship between projects, packages, or other entities.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">BoundedContext -&gt; BoundedContext</code><code class="ont-pair-pill">CloudResource -&gt; CloudResource</code><code class="ont-pair-pill">CloudResource -&gt; Member</code><code class="ont-pair-pill">Domain -&gt; Domain</code><code class="ont-pair-pill">Module -&gt; Library</code><code class="ont-pair-pill">Module -&gt; Package</code> <code class="ont-pair-pill">+3 more</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">DEPLOYS</code></td>
                    <td>Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">CloudResource -&gt; Database</code><code class="ont-pair-pill">CloudResource -&gt; ExternalService</code><code class="ont-pair-pill">CloudResource -&gt; Topic</code><code class="ont-pair-pill">CloudResource -&gt; Workload</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">HOSTED_IN</code></td>
                    <td>Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">CloudResource -&gt; Cloud</code><code class="ont-pair-pill">Database -&gt; Cloud</code><code class="ont-pair-pill">ExternalService -&gt; Cloud</code><code class="ont-pair-pill">Topic -&gt; Cloud</code><code class="ont-pair-pill">Workload -&gt; Cloud</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">IMPLEMENTED_BY</code></td>
                    <td>Links a library package to the project that implements or encapsulates it.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Database -&gt; CloudResource</code><code class="ont-pair-pill">ExternalService -&gt; CloudResource</code><code class="ont-pair-pill">Message -&gt; Type</code><code class="ont-pair-pill">Module -&gt; Project</code><code class="ont-pair-pill">Package -&gt; Project</code><code class="ont-pair-pill">Policy -&gt; Type</code> <code class="ont-pair-pill">+3 more</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">INHERITS_FROM</code></td>
                    <td>Links a class/interface to its base class or inherited interface.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Type -&gt; Type</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">OF_TYPE</code></td>
                    <td>Links a member variable or field to its declared type.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Member -&gt; Type</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">POTENTIAL_TYPE</code></td>
                    <td>Links a variable or parameter to concrete classes that implement its declared interface type.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Type -&gt; Type</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">PRODUCES</code></td>
                    <td>Indicates that a library project builds and produces a package.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Package -&gt; Project</code><code class="ont-pair-pill">Project -&gt; Package</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">REFERENCES</code></td>
                    <td>Links a child database table to a parent table via a foreign key constraint.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Table -&gt; Table</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">TESTS</code></td>
                    <td>Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">TestSuite -&gt; Module</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">USES_GIT</code></td>
                    <td>Links the workspace to its repository configuration.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Project -&gt; GitSettings</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--type_dependency">USES_TYPE</code></td>
                    <td>Links a calling function or type reference to the type it instantiates or references.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Function -&gt; Type</code><code class="ont-pair-pill">Type -&gt; Type</code></div></td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>

          <div class="ont-rel-cat-block">
            <div class="ont-rel-cat-head">
              <h3>Containment &amp; Location</h3>
              <span class="ont-layer-count">9 relationship types</span>
            </div>
            <p class="panel-copy">Physical file declarations, folder hierarchy, and resource ownership.</p>
            <div class="table-surface">
              <table class="bench-table catalog-table">
                <thead>
                  <tr>
                    <th scope="col">Relationship</th>
                    <th scope="col">Semantics</th>
                    <th scope="col">Edge Properties</th>
                    <th scope="col">Connected Entities</th>
                  </tr>
                </thead>
                <tbody>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">BELONGS_TO</code></td>
                    <td>Links an entity to its parent project or container.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">EntryPoint -&gt; Project</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">CONTAINS</code></td>
                    <td>Represents directory structure containment or syntactic scoping of elements.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">BoundedContext -&gt; Database</code><code class="ont-pair-pill">BoundedContext -&gt; Module</code><code class="ont-pair-pill">BoundedContext -&gt; Topic</code><code class="ont-pair-pill">Database -&gt; DbSchema</code><code class="ont-pair-pill">DbSchema -&gt; Procedure</code><code class="ont-pair-pill">DbSchema -&gt; Table</code> <code class="ont-pair-pill">+14 more</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">DECLARED_IN</code></td>
                    <td>Links a syntactic type, function, or member declaration to its physical declaring source file.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Cache -&gt; File</code><code class="ont-pair-pill">CallArgument -&gt; File</code><code class="ont-pair-pill">CallLiteral -&gt; File</code><code class="ont-pair-pill">Cloud -&gt; File</code><code class="ont-pair-pill">CloudResource -&gt; File</code><code class="ont-pair-pill">Database -&gt; File</code> <code class="ont-pair-pill">+17 more</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">DECLARES</code></td>
                    <td>Indicates that a container entity declares a sub-entity.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Endpoint -&gt; Scope</code><code class="ont-pair-pill">Function -&gt; Function</code><code class="ont-pair-pill">Function -&gt; Member</code><code class="ont-pair-pill">Function -&gt; Scope</code><code class="ont-pair-pill">Function -&gt; Type</code><code class="ont-pair-pill">Type -&gt; Type</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">DEFINES</code></td>
                    <td>Indicates that an entity defines a particular property or configuration.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">BoundedContext -&gt; Type</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">HAS_MEMBER</code></td>
                    <td>Links a type declaration to its declared member variables or fields.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Type -&gt; Member</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">HAS_METHOD</code></td>
                    <td>Links a type declaration to its declared methods or functions.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Type -&gt; Function</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">LOCATED_IN</code></td>
                    <td>Links a project to the physical folder or files structure where it is located.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">Project -&gt; Folder</code></div></td>
                  </tr>
                  <tr>
                    <td><code class="ont-edge-tag ont-edge-tag--structural">OWNS</code></td>
                    <td>Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.</td>
                    <td><code>line</code></td>
                    <td><div class="ont-pairs-wrap"><code class="ont-pair-pill">BoundedContext -&gt; Table</code><code class="ont-pair-pill">Module -&gt; Table</code></div></td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>
        </div>
      </div>
    </section>`},"/benchmarks":{routePath:"/benchmarks",pageKind:"benchmarks",title:"CodeExplorer (ce) Benchmarks Catalog",description:"Catalog of 10 reproducible benchmarks comparing CodeExplorer (ce) against codebase-memory-mcp (CBM), Graphify, ArchUnit, and ripgrep across brownfield feature tasks, architectural gates, multi-hop audits, and graph indexing.",canonical:"https://code-explorer.app/benchmarks",ogUrl:"https://code-explorer.app/benchmarks",ogTitle:"CodeExplorer (ce) Benchmarks Catalog",ogDescription:"Catalog of 10 reproducible benchmarks comparing CodeExplorer (ce) against codebase-memory-mcp (CBM), Graphify, ArchUnit, and ripgrep across brownfield feature tasks, architectural gates, multi-hop audits, and graph indexing.",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="hero-top">
          <div>
            <h1 class="hero-title">Benchmarks: real-life coding, AI audits &amp; graph engines.</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              We evaluate CodeExplorer across three complementary tracks:<br>
              1. Real-Life Feature Coding &amp; Guardrails (measuring implementation speed, test passage, and whether an agent catches or ships hidden architectural violations).<br>
              2. Autonomous Multi-Hop Audits (measuring time, tokens, and recall on read-only blast-radius and data-lineage discovery).<br>
              3. Graph Engine Head-to-Head (measuring cold scan speed, RAM, query latency, and recall without an LLM).
            </p>
          </div>
        </div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Real-life feature coding &amp; architectural guardrails.</h2>
          <p class="band-lede">
            Everyday engineering goes beyond read-only search: developers ask AI agents to implement new endpoints, service orchestration, and unit tests in brownfield repositories where existing code contains legacy shortcuts. Measures implementation speed, unit test passage, and whether the agent catches and self-heals architectural violations before finishing.
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Track 1: Real-life feature coding and architectural guardrails">
          <div class="table-caption-bar">
            <span>Track 1: Real-Life Feature Implementation &amp; Pre-Commit Guardrails (Cases 10, 09, 08, 07 &amp; 06)</span>
            <span class="measured">Full runtime transcripts &amp; git diffs</span>
          </div>
          <table class="bench-table catalog-table">
            <thead>
              <tr>
                <th>Case Study</th>
                <th>Engineering Task &amp; Codebase</th>
                <th>Compared Tools</th>
                <th>Speed, Guardrails &amp; Outcome</th>
                <th>Report</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong><a href="/benchmarks/10-cqrs-read-write-invariants">Case Study 10</a></strong><br><span class="tone-muted">13 CQRS Repos</span></td>
                <td>Trace <code>QueryHandler</code> contracts and <code>HTTP GET</code> routes across DI and mediator buses down to SQL/ORM writes (<code>SIG-CQRS-001..003</code>).</td>
                <td>CodeExplorer<br>vs<br>ArchUnit</td>
                <td class="cell-win" data-bind-html="catalog.cs10_outcome"><strong class="tone-ok">97 QueryHandlers traced</strong> across 6 repos (29/29 clean in modular-monolith)<br><strong class="tone-ok">2 QueryBus + 8 GET write paths</strong> caught past DI interfaces<br><strong>0 tokens ($0.00)</strong> · 3 built-in Cypher gates</td>
                <td><a href="/benchmarks/10-cqrs-read-write-invariants" class="btn btn--primary">Read Case 10</a></td>
              </tr>
              <tr>
                <td><strong><a href="/benchmarks/09-zero-spoiler-context-pack-vs-bare-agent">Case Study 09</a></strong><br><span class="tone-muted">twentyhq/twenty (6 Runs)</span></td>
                <td>Zero-spoiler constructive coding benchmark across 3 multi-module tickets (API key revocation lifecycle, app public-domain DNS teardown, subdomain collision guard) with 100% symmetric architectural rules, comparing Bare Agent (<code>rg</code> + <code>read_file</code>) against CodeExplorer One-Shot Context Pack.</td>
                <td>CodeExplorer<br>vs<br>ripgrep</td>
                <td class="cell-win" data-bind-html="catalog.cs09_outcome"><strong class="tone-ok">~2.2× fewer input tokens</strong> (~3.1M vs ~6.9M)<br><strong class="tone-ok">~1.9× fewer file reads &amp; ~1.4× faster</strong> (55 vs 104 reads, 19m 38s vs 28m 02s)<br><strong>15/15 Jest specs &amp; 21/21 SIG gates pass</strong> (0 rg calls needed in Task 2)</td>
                <td><a href="/benchmarks/09-zero-spoiler-context-pack-vs-bare-agent" class="btn btn--primary">Read Case 09</a></td>
              </tr>
              <tr>
                <td><strong><a href="/benchmarks/08-multi-task-architecture-suite-on-twenty">Case Study 08</a></strong><br><span class="tone-muted">twentyhq/twenty (4 Tasks)</span></td>
                <td>Implement 4 brownfield backend features &amp; unit test suites across auth, messaging, admin-panel, and domain (24,527 files, 2.49M LOC), comparing CBM against CodeExplorer pre-gate (Navigation Only) and post-gate (Navigation + Gates).</td>
                <td>CodeExplorer<br>vs<br>CBM</td>
                <td class="cell-win" data-bind-html="catalog.cs08_outcome"><strong class="tone-ok">0/4 vs 4/4 violated tasks</strong> (both copied [TOL] debt in 4/4 tasks; ce gate check fixed 4/4 in 1 turn, 0 bypasses)<br><strong class="tone-ok">~1.3× faster suite total</strong> (34m 14s vs 44m 6s across 4 tasks; $0.48 vs $0.48)<br><strong>14/14 unit tests pass for both</strong> (CBM shipped 4 cross-module / transport leaks)</td>
                <td><a href="/benchmarks/08-multi-task-architecture-suite-on-twenty" class="btn btn--primary">Read Case 08</a></td>
              </tr>
              <tr>
                <td><strong><a href="/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty">Case Study 07</a></strong><br><span class="tone-muted">twentyhq/twenty</span></td>
                <td>Implement a new <code>suspendWorkspace</code> GraphQL mutation, service orchestration (cleanup job, billing cancellation, cache flush), and Jest unit tests across 46 TypeScript packages (24,527 files, 2.49M LOC) under 4 architectural gates with zero rule hints.</td>
                <td>CodeExplorer<br>vs<br>CBM</td>
                <td class="cell-win" data-bind-html="catalog.cs07_outcome"><strong class="tone-ok">~1.6× faster end-to-end</strong> (12m 59s vs 20m 25s; 10m 3s vs 15m 17s draft)<br><strong class="tone-ok">4/4 gates passed vs 1 new violation</strong> (pre-configured gate caught copied legacy debt; 1-turn fix)<br><strong>Both passed unit tests &amp; oxlint</strong> (4/4 vs 3/3 specs; CBM kept AdminPanelBillingService &rarr; emailingDomain)</td>
                <td><a href="/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty" class="btn">Read Case 07</a></td>
              </tr>
              <tr>
                <td><strong><a href="/benchmarks/06-precommit-architectural-guard">Case Study 06</a></strong><br><span class="tone-muted">argoproj/argo-cd</span></td>
                <td>Automated pre-commit architectural guard &amp; 4-phase SHA-256 ratchet walkthrough: enforce 6 invariant rules across 7 manifest projects (4,803 files), freeze legacy debt with line-shift immunity, block single-line PR leaks, and monotonically tighten baselines.</td>
                <td>CodeExplorer<br><span class="tone-muted">(Native SIG)</span></td>
                <td class="cell-win" data-bind-html="catalog.cs06_outcome"><strong class="tone-ok">55 ms native parallel check</strong><br><strong class="tone-ok">0 tokens ($0.00)</strong> · 4-phase SHA-256 ratchet<br><strong>6 of 6 gates evaluated</strong> (2 PASS, 1 WARN, 3 FAIL)</td>
                <td><a href="/benchmarks/06-precommit-architectural-guard" class="btn">Read Report</a></td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. Autonomous multi-hop architectural audits (time, tokens &amp; recall).</h2>
          <p class="band-lede">
            Identical model (Gemini 3.8 Flash), identical prompt, same pinned repository commit. Measures how fast an autonomous agent finishes a multi-hop architecture audit, how many tokens it burns, and whether it finds every affected service and table.
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Track 2: AI agent audit benchmarks">
          <div class="table-caption-bar">
            <span>Track 2: Multi-Hop Architectural Audit Workflows (Cases 01, 02 &amp; 05)</span>
            <span class="measured">Full runtime transcripts</span>
          </div>
          <table class="bench-table catalog-table">
            <thead>
              <tr>
                <th>Case Study</th>
                <th>Engineering Task &amp; Codebase</th>
                <th>Compared Tools</th>
                <th>Speed, Tokens &amp; Completeness</th>
                <th>Report</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong><a href="/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty">Case Study 01</a></strong><br><span class="tone-muted">twentyhq/twenty</span></td>
                <td>Find all DI service callers, class inheritance chains, BullMQ queue producers/consumers, and API-to-database write paths across 46 TypeScript packages (24,527 files, 2.49M LOC).</td>
                <td>CodeExplorer<br>vs<br>CBM</td>
                <td class="cell-win" data-bind-html="catalog.cs01_outcome"><strong>~6.0× faster</strong> (1m 33s vs 9m 15s)<br><strong>~7.0× fewer tokens</strong> (~242K vs ~1.7M)<br><strong>100% vs 3.4%</strong> native graph recall</td>
                <td><a href="/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty" class="btn btn--primary">Read Case 01</a></td>
              </tr>
              <tr>
                <td><strong><a href="/benchmarks/02-enterprise-microservices-deep-audit">Case Study 02</a></strong><br><span class="tone-muted">324 Microservices</span></td>
                <td>Full blast-radius audit across shared ORM tables, synchronous cross-service HTTP/RPC fan-in, and RabbitMQ/PubSub queues (13,782 files, TS + Go + SQL, zero schema hints).</td>
                <td>CodeExplorer<br>vs<br>ripgrep + Python</td>
                <td class="cell-win" data-bind-html="catalog.cs02_outcome"><strong>~7.0× faster</strong> (4m 16s vs 29m 52s)<br><strong>~25× fewer tokens</strong> (~686K vs ~17.2M)<br><strong>100% vs ~82%</strong> (rg missed 9 services)</td>
                <td><a href="/benchmarks/02-enterprise-microservices-deep-audit" class="btn">Read Case 02</a></td>
              </tr>
              <tr>
                <td><strong><a href="/benchmarks/05-polyglot-architecture-and-blast-radius">Case Study 05</a></strong><br><span class="tone-muted">OrchardCore</span></td>
                <td>4-part architectural governance, AppSec <code>AuthorizeAsync</code> audit, <code>YesSql.ISession</code> layer violations, <code>PublishedAsync</code> reactive pipeline, and <code>IContentManager</code> blast radius across 334 projects (7,837 files).</td>
                <td>CodeExplorer<br>vs<br>ripgrep</td>
                <td class="cell-win" data-bind-html="catalog.cs05_outcome"><strong class="tone-ok">~2.5× faster</strong> (4m 25s vs 11m 04s, 92 vs 193 turns)<br><strong class="tone-ok">~4.1× fewer tokens</strong> (~3.9M vs ~16.1M, ~2.9× cheaper)<br><strong>100% vs ~93%</strong> (331/331 vs 307/331 items)</td>
                <td><a href="/benchmarks/05-polyglot-architecture-and-blast-radius" class="btn">Read Case 05</a></td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band" style="border-bottom: none;">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">3. Graph engine head-to-head (no LLM in the loop).</h2>
          <p class="band-lede">
            Direct indexer and MCP server comparison on twenty (24,527 files) and immich (3,205 files) across 371 source-verified items: cold scan time, memory/disk footprint, query latency, and extraction recall.
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Track 3: Graph engine head-to-head benchmarks">
          <div class="table-caption-bar">
            <span>Track 3: Deterministic Indexer &amp; MCP Benchmarks (Cases 03 &amp; 04)</span>
            <span class="measured">371 automated ground-truth items (seed=42)</span>
          </div>
          <table class="bench-table catalog-table">
            <thead>
              <tr>
                <th>Case Study</th>
                <th>What Was Measured</th>
                <th>Compared Engines</th>
                <th>Indexing Speed &amp; Graph Recall</th>
                <th>Report</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong><a href="/benchmarks/03-code-explorer-vs-codebase-memory-mcp">Case Study 03</a></strong><br><span class="tone-muted">twenty + immich</span></td>
                <td>Cold indexing speed, RAM &amp; SQLite DB size, warm JSON-RPC query latency, basic code recall (130 items: routes, HTTP, calls, inheritance), and architecture recall (241 items: queues, ORM tables, SQL lineage).</td>
                <td>CodeExplorer<br>vs<br>CBM</td>
                <td class="cell-num" data-bind-html="catalog.cs03_outcome"><strong class="tone-ok">Scan: ~3.3× / ~2.5× faster</strong> (4.8s vs 15.9s; 36.4s vs 92.1s)<br><strong class="tone-ok">Basic Code: 100%</strong> vs 50% (130/130 vs 65/130)<br><strong class="tone-ok">DB &amp; Queues: ~98%</strong> vs 0% (235/241)</td>
                <td><a href="/benchmarks/03-code-explorer-vs-codebase-memory-mcp" class="btn">Read Case 03</a></td>
              </tr>
              <tr>
                <td><strong><a href="/benchmarks/04-code-explorer-vs-graphify">Case Study 04</a></strong><br><span class="tone-muted">twenty + immich</span></td>
                <td>Monorepo indexing scalability from 461k LOC (<code>immich</code>) to 2.49M LOC (<code>twenty</code>), cold MCP server startup time, and graph recall across all 371 items.</td>
                <td>CodeExplorer<br>vs<br>Graphify</td>
                <td class="cell-win" data-bind-html="catalog.cs04_outcome"><strong>~9.8× faster scan</strong> on immich (4.8s vs 46.9s)<br><strong>~19× faster</strong> on twenty (36.4s vs 11m 31s)<br><strong>Basic Code: 100%</strong> vs 37% · <strong>DB &amp; Queues: ~98%</strong></td>
                <td><a href="/benchmarks/04-code-explorer-vs-graphify" class="btn">Read Case 04</a></td>
              </tr>
            </tbody>
          </table>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-xl);" data-bind-html="catalog.participants_html">Tested participants &amp; versions across the benchmark suite:<br>
          1. CodeExplorer (ce): v1.77.0 to v2.3.1 (Native Rust v2.3.1 in Cases 03 &amp; 04, v2.2.1 in Case 06; .NET 10/11 in earlier agent runs; SQLite + Cypher, 19 MCP tools)<br>
          2. codebase-memory-mcp (CBM): v0.13.0 in Case 03; v0.12.1 in earlier agent runs (win32-x64 Go + SQLite binary, 17 MCP tools)<br>
          3. Graphify (graphifyy): v0.9.130 (Python 3.12, Tree-sitter + NetworkX --code-only, 13 MCP tools + 6 resources)<br>
          4. Lexical CLI Baseline: ripgrep (rg v14.1.1) + Python 3.10 (Case 02) + view_file<br>
          5. LLM Models: Gemini 3.8 Flash (Cases 01, 02, 05, 07 &amp; 08) &amp; Gemini 4 Argon (Medium) (Case 09, symmetric system prompts across paired runs)<br>
          6. Pinned Target Commits: twentyhq/twenty @ b9ef7107 (Case 01), twentyhq/twenty @ 12e8fae4 (Cases 03, 04, 07, 08 &amp; 09), immich-app/immich @ 2153d22f (Cases 03 &amp; 04), OrchardCMS/OrchardCore @ 05ad2d9a (Case 05), argoproj/argo-cd @ 58eefc9 (Case 06)</div>
      </div>
    </section>`},"/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty":{routePath:"/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty",pageKind:"benchmark-case",title:"Case Study 01: Agent Audit on twentyhq/twenty (CodeExplorer vs codebase-memory-mcp)",description:"",canonical:"https://code-explorer.app/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty",ogUrl:"https://code-explorer.app/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty",ogTitle:"Case Study 01: Agent Audit on twentyhq/twenty (CodeExplorer vs codebase-memory-mcp)",ogDescription:"",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 01: Agent Audit on twentyhq/twenty</span>
          </div>
          <span class="measured" data-bind="cs01.crumb_scale">46 packages, 24,527 files, 2.49M LOC</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 01: Autonomous agent audit on twentyhq/twenty (ce vs CBM).</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Two identical AI agents were given the same 4-part architectural audit on the public twentyhq/twenty monorepo with 100% word-for-word symmetric system prompts: one equipped with CodeExplorer and one equipped with codebase-memory-mcp (CBM). Both graphs were pre-indexed before the run.
            </p>
            <div class="hero-controls">
              <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty/results" target="_blank" rel="noopener" class="btn btn--primary">Inspect Outputs &amp; metrics.json</a>
              <a href="#prompts" class="btn">Inspect Tested Prompts</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs01.card_speedup">~6.0×</span>
            <h2 class="panel-title">Shorter Time to Answer</h2>
            <p class="panel-copy" data-bind-html="cs01.card_speed_copy">CodeExplorer answered in 1m 33s (2m 14s wall); CBM took 9m 15s (10m 34s wall).</p>
            <code class="panel-code" data-bind="cs01.card_turns_footer">7 turns vs 28 turns</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs01.card_tokens">~7.0×</span>
            <h2 class="panel-title">Fewer Input Tokens</h2>
            <p class="panel-copy" data-bind-html="cs01.card_tokens_copy">~242K cumulative input tokens vs ~1.7M tokens across the session.</p>
            <code class="panel-code" data-bind="cs01.card_cost_footer">$0.06 vs $0.23 (~3.9×)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool" data-bind="cs01.card_recall">100% vs 3.4%</span>
            <h2 class="panel-title">Native Graph Recall</h2>
            <p class="panel-copy" data-bind-html="cs01.card_recall_copy">CodeExplorer resolved 381 / 381 items directly from graph.db. CBM returned 13 / 381 (only self-calls).</p>
            <code class="panel-code" data-bind="cs01.card_recall_footer">0 source files read by ce</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading" data-bind="cs01.card_scripts">0 vs 3</span>
            <h2 class="panel-title">Fallback AST Scripts</h2>
            <p class="panel-copy" data-bind-html="cs01.card_scripts_copy">After 8 CBM queries returned 0 cross-file edges, the CBM agent wrote 3 custom TS AST scripts &amp; read 10 files.</p>
            <code class="panel-code" data-bind="cs01.card_scripts_footer">0 scripts vs 1,037 LOC of JS</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs01.participants_html">Tested participants:<br>
          1. CodeExplorer (ce): v1.77.2 (.NET 10, SQLite + OpenCypher)<br>
          2. codebase-memory-mcp (CBM): v0.12.1 (Go + SQLite)<br>
          3. LLM Model: Gemini 3.8 Flash (100% symmetric system prompts)<br>
          4. Target Repository: twentyhq/twenty (commit b9ef7107, 46 packages, 24,527 files, 2.49M LOC)</div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Execution telemetry scorecard.</h2>
          <p class="band-lede">
            All metrics are extracted directly from the runtime logs (transcript_full.jsonl) of conversations <code data-bind="cs01.conv_ce">4a49e7f1</code> (ce) and <code data-bind="cs01.conv_cbm">9a849d22</code> (CBM). Both agents ran under 100% word-for-word symmetric system prompts with zero pre-baked query examples.
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>End-to-End Agent Execution Telemetry on twentyhq/twenty (24,527 files, 100% Symmetric Prompts)</span>
            <span class="measured">Simultaneous Paired A/B Run</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Metric</th>
                <th>CBM (cbm + rg + 3 AST Scripts)</th>
                <th>CodeExplorer (ce Graph Only)</th>
                <th>Delta</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Time to Answer (<code>send_message</code>)</td>
                <td class="cell-loss" data-bind="cs01.tbl_time_cbm">555 s (9m 15s)</td>
                <td class="cell-win" data-bind="cs01.tbl_time_ce">93 s (1m 33s)</td>
                <td class="cell-win" data-bind="cs01.tbl_time_delta">6.0× faster (-7m 42s)</td>
              </tr>
              <tr>
                <td>Total Session Wall-Clock</td>
                <td class="cell-loss" data-bind="cs01.tbl_wall_cbm">634 s (10m 34s)</td>
                <td class="cell-win" data-bind="cs01.tbl_wall_ce">134 s (2m 14s)</td>
                <td class="cell-win" data-bind="cs01.tbl_wall_delta">4.7× faster (-8m 20s)</td>
              </tr>
              <tr>
                <td>LLM Reasoning Turns</td>
                <td class="cell-loss" data-bind="cs01.tbl_turns_cbm">28 turns (67 steps)</td>
                <td class="cell-win" data-bind="cs01.tbl_turns_ce">7 turns (23 steps)</td>
                <td class="cell-win" data-bind="cs01.tbl_turns_delta">4.0× fewer turns</td>
              </tr>
              <tr>
                <td>Total Tool Calls</td>
                <td class="cell-loss" data-bind-html="cs01.tbl_calls_cbm">37 (8 <code>cbm</code>, 15 <code>rg</code>/Node, 10 <code>view_file</code>, 3 scripts, 1 <code>send_message</code>)</td>
                <td class="cell-win" data-bind-html="cs01.tbl_calls_ce">15 (1 <code>ce taxonomy</code>, 13 <code>ce query</code>, 0 file reads, 1 <code>send_message</code>)</td>
                <td class="cell-win" data-bind="cs01.tbl_calls_delta">2.5× fewer calls (0 file reads)</td>
              </tr>
              <tr>
                <td>Raw Tool Output Ingested</td>
                <td class="cell-num" data-bind="cs01.tbl_payload_cbm">243 KB (~60.8K tokens)</td>
                <td class="cell-win" data-bind="cs01.tbl_payload_ce">82.1 KB (~20.5K tokens)</td>
                <td class="cell-win" data-bind="cs01.tbl_payload_delta">3.0× smaller payload</td>
              </tr>
              <tr>
                <td>Cumulative Input Tokens</td>
                <td class="cell-loss" data-bind="cs01.tbl_in_cbm">1,678,913 tokens (129K uncached + 1.55M cached)</td>
                <td class="cell-win" data-bind="cs01.tbl_in_ce">241,528 tokens (52.5K uncached + 189.0K cached)</td>
                <td class="cell-win" data-bind="cs01.tbl_in_delta">7.0× fewer input tokens</td>
              </tr>
              <tr>
                <td>Generated Output Tokens</td>
                <td class="cell-num" data-bind="cs01.tbl_out_cbm">29,139 tokens</td>
                <td class="cell-win" data-bind="cs01.tbl_out_ce">7,741 tokens</td>
                <td class="cell-win" data-bind="cs01.tbl_out_delta">3.8× fewer output tokens</td>
              </tr>
              <tr>
                <td>API Cost w/ 90% Cache Discount (Flash / Pro)</td>
                <td class="cell-num" data-bind="cs01.tbl_cost_cbm">$0.23 / $0.86</td>
                <td class="cell-win" data-bind="cs01.tbl_cost_ce">$0.06 / $0.22</td>
                <td class="cell-win" data-bind="cs01.tbl_cost_delta">3.9× cheaper</td>
              </tr>
              <tr>
                <td>Direct Graph Recall (No Fallback)</td>
                <td class="cell-loss" data-bind="cs01.tbl_rec_cbm">3.4% (13 / 381 items)</td>
                <td class="cell-win" data-bind="cs01.tbl_rec_ce">100% (381 / 381 items)</td>
                <td class="cell-win" data-bind="cs01.tbl_rec_delta">29× more items from graph</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. Why the CBM agent abandoned codebase-memory-mcp after 8 queries.</h2>
          <p class="band-lede">
            In Turns 1 to 5, cbm_twenty_audit_agent ran get_graph_schema and 7 query_graph calls across all four tasks. Because CBM returned zero cross-file relationships, the agent fell back to writing 3 custom TypeScript Compiler AST scripts:
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Native Graph Recall Across Tasks 1 to 4</span>
            <span class="measured">381 Ground-Truth Items</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Audit Task</th>
                <th>GT Items</th>
                <th>CBM Graph Only</th>
                <th>CBM + 3 AST Scripts</th>
                <th>CodeExplorer Graph Only</th>
                <th>Root Cause of CBM Graph Gap</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong>Task 1: Cross-Module DI Call Fan-In</strong><br><code>BillingSubscriptionService</code>, <code>ThrottlerService</code>, <code>AccessTokenService</code></td>
                <td class="cell-num">93</td>
                <td class="cell-loss">13 / 93 (14%)<br>(0 / 80 DI calls)</td>
                <td class="cell-win">93 / 93 (100%)</td>
                <td class="cell-win">93 / 93 (100%)</td>
                <td>Tracks intra-class <code>this.method()</code> calls (13) but does not resolve constructor-injected services across files (0/80).</td>
              </tr>
              <tr>
                <td><strong>Task 2: Inheritance &amp; Interfaces</strong><br><code>SyncableEntity</code>, <code>WorkspaceRelatedEntity</code>, <code>WorkspaceEntityMigrationBuilderService</code>, <code>WorkspaceResolverBuilderFactoryInterface</code></td>
                <td class="cell-num">167</td>
                <td class="cell-loss">0 / 167 (0%)</td>
                <td class="cell-win">167 / 167 (100%)</td>
                <td class="cell-win">167 / 167 (100%)</td>
                <td>Does not link <code>INHERITS</code> / <code>IMPLEMENTS</code> across TypeScript module imports.</td>
              </tr>
              <tr>
                <td><strong>Task 3: BullMQ Queue Topology</strong><br>Producers (39) &amp; Consumers (37) across 5 queues</td>
                <td class="cell-num">76</td>
                <td class="cell-loss">0 / 76 (0%)</td>
                <td class="cell-win">76 / 76 (100%)</td>
                <td class="cell-win">76 / 76 (100%)</td>
                <td>Does not model NestJS <code>@InjectMessageQueue</code> or <code>@Processor</code> decorators.</td>
              </tr>
              <tr>
                <td><strong>Task 4: API-to-DB Write Lineage</strong><br>GraphQL <code>@Mutation</code> / REST &rarr; Service (0..3 hops) &rarr; TypeORM <code>Table</code></td>
                <td class="cell-num">45</td>
                <td class="cell-loss">0 / 45 (0%)</td>
                <td class="cell-win">45 / 45 (100%)</td>
                <td class="cell-win">45 / 45 (100%)</td>
                <td>Does not model TypeORM <code>@Entity</code> tables, repository write methods, or GraphQL <code>@Mutation</code> endpoints.</td>
              </tr>
              <tr class="row-total">
                <td>Total Across All 4 Tasks</td>
                <td class="cell-num">381</td>
                <td class="cell-loss">13 / 381 (3.4%)</td>
                <td class="cell-win">381 / 381 (100%)</td>
                <td class="cell-win">381 / 381 (100%)</td>
                <td><code>ce</code> solved the audit in 1m 33s from <code>graph.db</code>; <code>CBM</code> required 3 custom AST scripts + 10 file reads.</td>
              </tr>
            </tbody>
          </table>
        </div>

        <div class="sub-block">
          <h3 class="sub-title">Verbatim Thinking Traces from CBM Agent (Steps 7 &amp; 16)</h3>
          <pre class="code-block">// Step 7 (14:21:13 UTC):
"\`codebase-memory-mcp\`'s output for Task 1 is limited to intra-class method calls, neglecting inter-class dependency
injection calls. This suggests a potential flaw in how it identifies and retrieves method call information across class boundaries."

// Step 16 (14:22:19 UTC):
"\`codebase-memory-mcp\` failed to extract critical relationships from the TypeScript codebase, specifically inheritance,
implementation details, dependency injection calls, and interactions with queuing systems and database ORMs. A new script,
either in Python or Node.js with the TypeScript compiler, is needed to accurately extract this information."</pre>
        </div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">3. Turn-by-turn context accumulation curve.</h2>
          <p class="band-lede" data-bind-html="cs01.sec3_lede">Every LLM turn re-sends the active conversation history. Because the CodeExplorer agent finished in 7 turns while the CBM agent iterated through 28 turns of AST script writing and file reading, cumulative billed input tokens differed by ~7.0× (~242K vs ~1.7M).</p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Active Context &amp; Cumulative Billed Input Tokens Across All 28 Turns</span>
            <span class="measured">Source: results/metrics.json</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Turn / Stage</th>
                <th>CBM Agent Context<br><span class="tone-muted">Cumulative Input</span></th>
                <th>CodeExplorer Agent Context<br><span class="tone-muted">Cumulative Input</span></th>
                <th>Agent Activity</th>
              </tr>
            </thead>
            <tbody data-bind-html="cs01.turns_tbody">
              <tr>
                <td>Turn 1</td>
                <td class="cell-num">13,697&nbsp;tokens<br><span class="tone-muted">13,697&nbsp;total</span></td>
                <td class="cell-num">18,091&nbsp;tokens<br><span class="tone-muted">18,091&nbsp;total</span></td>
                <td>Both agents inspect their graph schema (<code>get_graph_schema</code> vs <code>ce taxonomy</code>).</td>
              </tr>
              <tr>
                <td>Turn 2</td>
                <td class="cell-num">14,644&nbsp;tokens<br><span class="tone-muted">28,341&nbsp;total</span></td>
                <td class="cell-num">19,921&nbsp;tokens<br><span class="tone-muted">38,012&nbsp;total</span></td>
                <td>Both agents dispatch parallel Cypher queries (3 in <code>CBM</code>, 5 in <code>ce</code>).</td>
              </tr>
              <tr>
                <td>Turn 3</td>
                <td class="cell-num">19,412&nbsp;tokens<br><span class="tone-muted">47,753&nbsp;total</span></td>
                <td class="cell-num">30,559&nbsp;tokens<br><span class="tone-muted">68,571&nbsp;total</span></td>
                <td><code>ce</code> queries Task 1 and Task 3 without file paths and inspects Task 4 tables/endpoints; <code>CBM</code> gets 0 rows on <code>INHERITS|IMPLEMENTS</code>.</td>
              </tr>
              <tr>
                <td>Turn 4</td>
                <td class="cell-num">20,468&nbsp;tokens<br><span class="tone-muted">68,221&nbsp;total</span></td>
                <td class="cell-num">39,397&nbsp;tokens<br><span class="tone-muted">107,968&nbsp;total</span></td>
                <td><code>ce</code> runs 0 to 3 hop <code>Endpoint &rarr; Function &rarr; WRITES_TO &rarr; Table</code> lineage queries for Task 4; <code>CBM</code> retries <code>INHERITS|IMPLEMENTS</code> (0 rows).</td>
              </tr>
              <tr>
                <td>Turn 5</td>
                <td class="cell-num">20,986&nbsp;tokens<br><span class="tone-muted">89,207&nbsp;total</span></td>
                <td class="cell-num">41,397&nbsp;tokens<br><span class="tone-muted">149,365&nbsp;total</span></td>
                <td><code>ce</code> verifies <code>Query</code> write paths and max inheritance depth; <code>CBM</code> runs its 8th empty query and switches to <code>rg</code>.</td>
              </tr>
              <tr>
                <td>Turn 6 (<code>ce</code> Answers @ 1m 33s)</td>
                <td class="cell-num">26,845&nbsp;tokens<br><span class="tone-muted">116,052&nbsp;total</span></td>
                <td class="cell-win">43,424&nbsp;tokens<br>192,789&nbsp;total</td>
                <td><code>ce</code> agent sends its complete 4-part audit report (381 / 381 items, 100% recall) via <code>send_message</code> at 93.0 s.</td>
              </tr>
              <tr>
                <td>Turn 7 (<code>ce</code> Done @ 2m 14s)</td>
                <td class="cell-num">34,652&nbsp;tokens<br><span class="tone-muted">150,704&nbsp;total</span></td>
                <td class="cell-win">48,739&nbsp;tokens<br>241,528&nbsp;total</td>
                <td><code>ce</code> session finishes at 134.0 s; <code>CBM</code> agent locates the local <code>typescript</code> compiler package.</td>
              </tr>
              <tr>
                <td>Turn 8</td>
                <td class="cell-num">35,270&nbsp;tokens<br><span class="tone-muted">185,974&nbsp;total</span></td>
                <td class="cell-num tone-muted">&minus;</td>
                <td><code>CBM</code> agent inspects TypeORM entities and BullMQ queue decorators via <code>rg</code> before writing custom AST scripts.</td>
              </tr>
              <tr>
                <td>Turns 9 to 10</td>
                <td class="cell-num">40,330&nbsp;tokens<br><span class="tone-muted">261,810&nbsp;total</span></td>
                <td class="cell-num tone-muted">&minus;</td>
                <td>Writes and executes <code>audit_part123.cjs</code> (342 LOC of custom TS Compiler AST code) for Tasks 1 to 3.</td>
              </tr>
              <tr>
                <td>Turns 11 to 16</td>
                <td class="cell-num">66,022&nbsp;tokens<br><span class="tone-muted">591,310&nbsp;total</span></td>
                <td class="cell-num tone-muted">&minus;</td>
                <td>Writes and executes <code>audit_part4.cjs</code> (345 LOC), inspects truncated tool outputs, and runs follow-up <code>rg</code> checks.</td>
              </tr>
              <tr>
                <td>Turns 17 to 19</td>
                <td class="cell-num">78,629&nbsp;tokens<br><span class="tone-muted">817,158&nbsp;total</span></td>
                <td class="cell-num tone-muted">&minus;</td>
                <td>Writes and executes <code>verify_part3_and_4.cjs</code> (350 LOC) to refine TypeORM repository and <code>entityManager</code> write detection.</td>
              </tr>
              <tr>
                <td>Turns 20 to 26</td>
                <td class="cell-num">99,628&nbsp;tokens<br><span class="tone-muted">1,469,621&nbsp;total</span></td>
                <td class="cell-num tone-muted">&minus;</td>
                <td>Runs <code>rg</code> and reads 6 source files (GraphQL resolvers, services, and <code>ApiPath.ts</code>) via <code>view_file</code> to verify routes.</td>
              </tr>
              <tr>
                <td>Turn 27 (<code>CBM</code> Answers @ 9m 15s)</td>
                <td class="cell-loss">100,346&nbsp;tokens<br>1,569,967&nbsp;total</td>
                <td class="cell-num tone-muted">&minus;</td>
                <td><code>CBM</code> agent sends its final audit report via <code>send_message</code> at 555.0 s.</td>
              </tr>
              <tr>
                <td>Turn 28 (<code>CBM</code> Done @ 10m 34s)</td>
                <td class="cell-loss">108,946&nbsp;tokens<br>1,678,913&nbsp;total</td>
                <td class="cell-num tone-muted">&minus;</td>
                <td><code>CBM</code> session finishes at 634.0 s total wall-clock.</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep" style="border-bottom: none;">
      <div class="wrap">
        <div id="prompts" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">
          <div class="prompt-stack-head">
            <h2 class="prompt-stack-title">4. Reproducibility: tested prompts &amp; 100% symmetric agent instructions.</h2>
            <span class="prompt-stack-note">Click any drawer below to expand verbatim prompt text</span>
          </div>
          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Task Prompt</span>
                <span>prompts/task-prompt.md: Shared 4-Part Audit Task Given Identically to Both Agents</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/01-agent-audit-ce-vs-cbm-on-twenty/prompts/task-prompt.md">Perform a comprehensive, 4-part architectural audit on the \`twenty\` monorepo located at \`./repos/twenty\` (\`24,527\` tracked files across \`46\` packages). Answer all four architectural questions below with 100% completeness (do not guess, truncate, or omit items; exclude \`.spec.ts\` / \`.test.ts\` / \`__tests__\` test files). To keep both query outputs and your final report concise, **do not include file path columns** and **use compact grouped bullet lists** rather than wide multi-line Markdown tables:

1. **Task 1 — Service Method Call Graph &amp; DI Fan-In (\`Layer 3\`)**:
   Identify every non-test caller function/method (\`CallerClass.callerMethod\` and target \`calleeMethod\`) across the monorepo that invokes any method on these 3 core services:
   - \`BillingSubscriptionService\`
   - \`ThrottlerService\`
   - \`AccessTokenService\`
   Group by target service, report the total call pair count (\`totalCallPairs\`) for each service, and list \`callerMethod -&gt; calleeMethod\` pairs grouped compactly by \`CallerClass\`.

2. **Task 2 — Multi-Hop Class Inheritance &amp; Interface Realization (\`Layer 3\`)**:
   List every non-test class/type name (\`className\`) across the monorepo that:
   (a) Inherits **directly or transitively (1 to 3 hops)** from \`SyncableEntity\`
   (b) Inherits **directly or transitively (1 to 3 hops)** from \`WorkspaceRelatedEntity\` (include both direct 1-hop subclasses and 2-hop transitive subclasses)
   (c) Inherits (directly or transitively) from \`WorkspaceEntityMigrationBuilderService\`
   (d) Implements the \`WorkspaceResolverBuilderFactoryInterface\` interface
   For each of (a), (b), (c), and (d), report the exact total count and a compact comma-separated list of \`className\` values (grouped by hop distance where applicable).

3. **Task 3 — Asynchronous BullMQ Queue Producers &amp; Consumers (\`Layer 4\`)**:
   For each of the following 5 BullMQ queues in \`twenty\`:
   - \`webhook-queue\`
   - \`workspace-queue\`
   - \`campaign-queue\`
   - \`ai-queue\`
   - \`delete-cascade-queue\`
   Identify every non-test \`ClassName.methodName\` that:
   (a) **Publishes / enqueues** jobs to the queue, and
   (b) **Subscribes / processes** jobs from the queue.
   Report exact counts and a compact comma-separated list of \`ClassName.methodName\` per queue and role.

4. **Task 4 — End-to-End API-to-Database Write Lineage (\`Layer 4–5\`)**:
   For each of the following 4 database tables:
   - \`billingSubscription\`
   - \`billingCustomer\`
   - \`connectedAccount\`
   - \`messageChannel\`
   Identify every incoming GraphQL (\`@Mutation\` / \`@Query\`) or REST (\`@Controller\`) endpoint and its handler/resolver method (\`endpointName\`, \`httpMethod\`/operation, and \`HandlerClass.handlerMethodName\`) that **writes (\`WRITES_TO\` — inserts, updates, saves, upserts, or deletes)** to that table either directly (\`0\` hops) or within \`1 to 3\` function call hops (\`Endpoint -&gt; Handler/Resolver -&gt; Service -&gt; Repository/Query -&gt; Table\`). Provide the distinct count and compact list of \`endpointName (httpMethod) -&gt; HandlerClass.handlerMethodName\` per table.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--win">System Prompt (ce)</span>
                <span>prompts/ce-agent.md: System Instructions for CodeExplorer Agent (ce_twenty_audit_agent)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/01-agent-audit-ce-vs-cbm-on-twenty/prompts/ce-agent.md"># Agent System Instructions (\`ce_twenty_audit_agent\`)

You are an expert software architect and researcher equipped with the **CodeExplorer CLI (\`ce\`)** plus standard filesystem/search tools (\`rg\`, \`read_file\`, Python/PowerShell scripts).
You are analyzing the \`twenty\` monorepo at \`./repos/twenty\` (\`24,527\` tracked files, \`46\` packages), which is pre-indexed in \`./repos/twenty/.codeexplorer/graph.db\`.

CRITICAL BENCHMARK RULES:
1. Use your assigned graph CLI (\`ce\`) as your primary source of truth. First inspect the graph schema to understand available node labels and relationships. If and only if the graph does not contain the relationships needed to answer a question completely, you may fall back to \`rg\`, \`read_file\`, or scripts.
2. Available graph CLI commands (run via \`run_command\`):
   - Inspect schema &amp; ontology:
     \`ce taxonomy -d "./repos/twenty"\` (or \`ce --help\`)
   - Query graph (\`Cypher\`):
     \`ce query "&lt;CYPHER&gt;" -d "./repos/twenty" --no-truncate\`
   - Search symbols:
     \`ce search "&lt;QUERY&gt;" -d "./repos/twenty"\`
   - Trace callers/callees:
     \`ce callers "&lt;NAME&gt;" -d "./repos/twenty"\`
3. You are STRICTLY FORBIDDEN from running \`codebase-memory-mcp\` or accessing any CBM cache files. Always pass \`-g "!.codeexplorer/**"\` when running \`rg\`.
4. Do NOT modify or create any files inside \`./repos/twenty\`.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--cool">System Prompt (CBM)</span>
                <span>prompts/cbm-agent.md: System Instructions for codebase-memory-mcp Agent (cbm_twenty_audit_agent)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/01-agent-audit-ce-vs-cbm-on-twenty/prompts/cbm-agent.md"># Agent System Instructions (\`cbm_twenty_audit_agent\`)

You are an expert software architect and researcher equipped with the **\`codebase-memory-mcp\` CLI (\`codebase-memory-mcp\`)** plus standard filesystem/search tools (\`rg\`, \`read_file\`, Python/PowerShell scripts).
You are analyzing the \`twenty\` monorepo at \`./repos/twenty\` (\`24,527\` tracked files, \`46\` packages), which is pre-indexed in \`codebase-memory-mcp\` under project name \`twenty\`.

CRITICAL BENCHMARK RULES:
1. Use your assigned graph CLI (\`codebase-memory-mcp\`) as your primary source of truth. First inspect the graph schema to understand available node labels and relationships. If and only if the graph does not contain the relationships needed to answer a question completely, you may fall back to \`rg\`, \`read_file\`, or scripts.
2. Available graph CLI commands (run via \`run_command\`):
   - Inspect schema &amp; ontology:
     \`codebase-memory-mcp cli get_graph_schema --project twenty --format json\` (or \`codebase-memory-mcp --help\`)
   - Query graph (\`Cypher\`):
     \`codebase-memory-mcp cli query_graph --project twenty --query "&lt;CYPHER&gt;" --max-rows 5000 --max-output-tokens 100000 --format json\`
   - Search symbols:
     \`codebase-memory-mcp cli search_graph --project twenty --name-pattern "&lt;REGEX&gt;" --format json\`
   - Trace callers/callees:
     \`codebase-memory-mcp cli trace_path --project twenty --function-name "&lt;NAME&gt;" --direction inbound --format json\`
3. You are STRICTLY FORBIDDEN from running \`ce\`, \`codeexplorer\`, or accessing any \`.codeexplorer\` / \`graph.db\` files. Always pass \`-g "!.codeexplorer/**"\` when running \`rg\`.
4. Do NOT modify or create any files inside \`./repos/twenty\`.</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`},"/benchmarks/02-enterprise-microservices-deep-audit":{routePath:"/benchmarks/02-enterprise-microservices-deep-audit",pageKind:"benchmark-case",title:"Case Study 02: 324-Service Enterprise Multi-Repo Audit (CodeExplorer vs ripgrep)",description:"",canonical:"https://code-explorer.app/benchmarks/02-enterprise-microservices-deep-audit",ogUrl:"https://code-explorer.app/benchmarks/02-enterprise-microservices-deep-audit",ogTitle:"Case Study 02: 324-Service Enterprise Multi-Repo Audit (CodeExplorer vs ripgrep)",ogDescription:"",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 02: 324-Service Enterprise Multi-Repo Audit</span>
          </div>
          <span class="measured">450 modules (324 services, 13,782 files, TS + Go + SQL)</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 02: 324-service enterprise multi-repo audit (ce vs ripgrep).</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Two identical AI agents executed a 4-part cross-service architectural audit on a distributed multi-repo microservices workspace (324 independent microservice repositories, 93 shared library repositories, 33 workers, 13,782 source files) under symmetric system prompts with zero schema hints: one using ripgrep + Python scripts + view_file, and one using CodeExplorer (ce taxonomy + ce query + view_file).
            </p>
            <div class="hero-controls">
              <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/02-enterprise-microservices-deep-audit/results" target="_blank" rel="noopener" class="btn btn--primary">Inspect Outputs &amp; metrics.json</a>
              <a href="#prompts" class="btn">Inspect Tested Prompts</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs02.card_speedup">~7.0×</span>
            <h2 class="panel-title">Shorter Time to Answer</h2>
            <p class="panel-copy" data-bind-html="cs02.card_speed_copy">4m 16s (256s) with CodeExplorer (including ce taxonomy discovery) vs 29m 52s (1,792s) with ripgrep + Python scripts.</p>
            <code class="panel-code" data-bind="cs02.card_turns_footer">18 turns vs 285 turns (~16×)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs02.card_tokens">~25×</span>
            <h2 class="panel-title">Fewer Input Tokens</h2>
            <p class="panel-copy" data-bind-html="cs02.card_tokens_copy">~686K cumulative input tokens (0 compactions) vs ~17.2M post-compaction tokens.</p>
            <code class="panel-code" data-bind="cs02.card_cost_footer">$0.10 vs $1.15 (~11×)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool" data-bind="cs02.card_reads">16 vs 114</span>
            <h2 class="panel-title">Manual File Reads</h2>
            <p class="panel-copy" data-bind-html="cs02.card_reads_copy">Without schema hints in the prompt, the CodeExplorer agent discovered the 5-layer ontology via ce taxonomy and needed 16 file reads vs 114 file reads and 14 scripts.</p>
            <code class="panel-code" data-bind="cs02.card_reads_footer">27 tool calls vs 284 tool calls</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading" data-bind="cs02.card_recall">100% vs ~82%</span>
            <h2 class="panel-title">Blast-Radius Recall</h2>
            <p class="panel-copy">Both agents tied at 100% on Tasks 1 &amp; 4. On Task 2, ripgrep missed 9 RTB microservices wired via environment host constants.</p>
            <code class="panel-code" data-bind="cs02.card_recall_footer">83/83 callers vs 9 services missed</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs02.participants_html">Tested participants:<br>
          1. CodeExplorer (ce): v1.77.0 (.NET 10, SQLite + OpenCypher, schema v6: 209,271 nodes, 454,394 edges)<br>
          2. Lexical CLI Baseline: ripgrep (rg v14.1.1) + Python 3.10 + view_file<br>
          3. LLM Model: Gemini 3.8 Flash (symmetric system prompts with zero schema spoilers)<br>
          4. Target Workspace: Enterprise Multi-Repo Microservices System (450 independent service/library repositories, 324 services, 13,782 files; service names anonymized 1-to-1)</div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Execution telemetry scorecard.</h2>
          <p class="band-lede">
            Extracted from transcript_full.jsonl (conversations <code data-bind="cs02.conv_ce">3e1e9d36</code> for ce and ede04347 for ripgrep) and committed in benchmarks/02-enterprise-microservices-deep-audit/results/metrics.json. Neither agent received any schema hints or pre-baked Cypher templates in its system prompt.
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Paired A/B Agent Telemetry Across 324 Microservices (13,782 files, Zero Schema Hints)</span>
            <span class="measured">Symmetric Prompts</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Metric</th>
                <th data-bind-html="cs02.th_rg">ripgrep + Python (142 CLI runs + 114 file reads)</th>
                <th data-bind-html="cs02.th_ce">CodeExplorer (10 CLI runs + 16 file reads)</th>
                <th>Delta</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Time to Answer (<code>send_message</code>)</td>
                <td class="cell-loss" data-bind="cs02.tbl_time_rg">1,792.0 s (29 min 52 sec)</td>
                <td class="cell-win" data-bind="cs02.tbl_time_ce">256.0 s (4 min 16 sec)</td>
                <td class="cell-win" data-bind="cs02.tbl_time_delta">7.00× faster (-25m 36s)</td>
              </tr>
              <tr>
                <td>Total Session Wall-Clock</td>
                <td class="cell-loss" data-bind="cs02.tbl_wall_rg">1,962.0 s (32 min 42 sec)</td>
                <td class="cell-win" data-bind="cs02.tbl_wall_ce">332.0 s (5 min 32 sec)</td>
                <td class="cell-win" data-bind="cs02.tbl_wall_delta">5.91× faster (-27m 10s)</td>
              </tr>
              <tr>
                <td>LLM Reasoning Turns</td>
                <td class="cell-loss" data-bind="cs02.tbl_turns_rg">285 turns (584 steps)</td>
                <td class="cell-win" data-bind="cs02.tbl_turns_ce">18 turns (46 steps)</td>
                <td class="cell-win" data-bind="cs02.tbl_turns_delta">15.83× fewer turns (-93.7%)</td>
              </tr>
              <tr>
                <td>Total Tool Calls</td>
                <td class="cell-loss" data-bind-html="cs02.tbl_calls_rg">284 (142 <code>run_command</code>, 114 <code>view_file</code>, 14 <code>write_to_file</code>, 13 <code>manage_task</code>, 1 <code>send_message</code>)</td>
                <td class="cell-win" data-bind-html="cs02.tbl_calls_ce">27 (10 <code>run_command</code>, 16 <code>view_file</code>, 0 scripts written, 1 <code>send_message</code>)</td>
                <td class="cell-win" data-bind="cs02.tbl_calls_delta">10.52× fewer tool calls (7.13× fewer file reads)</td>
              </tr>
              <tr>
                <td>Raw Tool Output Ingested</td>
                <td class="cell-loss" data-bind="cs02.tbl_payload_rg">694,891 chars (~173,722 tokens)</td>
                <td class="cell-win" data-bind="cs02.tbl_payload_ce">262,638 chars (~65,659 tokens)</td>
                <td class="cell-win" data-bind="cs02.tbl_payload_delta">2.65× smaller tool payload</td>
              </tr>
              <tr>
                <td>Context Window Compactions</td>
                <td class="cell-loss">1 compaction (at Turn 162, 160.3K tokens)</td>
                <td class="cell-win">0 compactions</td>
                <td class="cell-win">0 context resets</td>
              </tr>
              <tr>
                <td>Cumulative Input Tokens (post-compaction)</td>
                <td class="cell-loss" data-bind="cs02.tbl_in_rg">68,776,567 chars (~17,194,141 tokens)</td>
                <td class="cell-win" data-bind="cs02.tbl_in_ce">2,742,953 chars (~685,738 est. / 1,314,308 API tokens)</td>
                <td class="cell-win" data-bind="cs02.tbl_in_delta">25.07× fewer input tokens (13.08× vs API)</td>
              </tr>
              <tr>
                <td>API Cost w/ 90% Cache Discount (Flash / Pro)</td>
                <td class="cell-loss" data-bind="cs02.tbl_cost_rg">$1.15 / $4.47</td>
                <td class="cell-win" data-bind="cs02.tbl_cost_ce">$0.10 / $0.38 ($0.17 / $0.66 API)</td>
                <td class="cell-win" data-bind="cs02.tbl_cost_delta">11.50× cheaper (Flash)</td>
              </tr>
              <tr>
                <td>Task-by-Task Recall</td>
                <td class="cell-num">100% on Tasks 1 &amp; 4; ~81% on Tasks 2 &amp; 3 (missed 9 RTB services &amp; 15+ callers)</td>
                <td class="cell-win">100% on all 4 tasks (all 9 RTB services &amp; callers verified)</td>
                <td class="cell-win">0 missed services</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. Breakdown of the 4 audit tasks (where ripgrep tied vs where it failed).</h2>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Task-Level Comparison Across 450 Modules</span>
            <span class="measured" data-bind="cs02.graph_scale">209,271 Nodes, 454,394 Edges in .codeexplorer/graph.db</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Task</th>
                <th>ripgrep + Python</th>
                <th>CodeExplorer</th>
                <th>Explanation</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong>Task 1: Shared DB Tables (&ge;3 ORM Entities)</strong></td>
                <td class="cell-win">100% (8/8 tables)</td>
                <td class="cell-win">100% (8/8 tables)</td>
                <td><strong>Tie on accuracy:</strong> <code>ripgrep</code> agent wrote Python scripts to scan <code>@Entity</code> / <code>@Table</code> decorators; <code>ce</code> discovered <code>(:Table)-[:IMPLEMENTED_BY]-&gt;(:Type)</code> via <code>ce taxonomy</code> (Turns 1 to 2).</td>
              </tr>
              <tr>
                <td><strong>Task 2: Outbound Service Call Fan-In (5 target services)</strong></td>
                <td class="cell-loss">~81% (missed 9 partner RTB services &amp; 15+ callers)</td>
                <td class="cell-win">100% (all 9 RTB services &amp; wrapper callers found)</td>
                <td><code>ripgrep</code> missed <code>WorkerCoreClientService.updateEndpoint</code> across 9 RTB services because the host URL was injected via an environment constant (<code>WORKER_CORE_API</code>). <code>ce</code> resolved all 9 via <code>(:Service)-[:CALLED_BY]-&gt;(:Function)</code>.</td>
              </tr>
              <tr>
                <td><strong>Task 3: Polyglot Messaging Topology (TS + Go)</strong></td>
                <td class="cell-num">Found core TS &amp; Go handlers; missed shared strategy publishers</td>
                <td class="cell-win">100% (all TS &amp; Go publishers, subscribers, and wrapper callers)</td>
                <td><code>ce</code> queried <code>Topic</code> edges (<code>PUBLISHED_BY</code> / <code>SUBSCRIBED_BY</code>) and verified constant-aliased topics via surgical <code>view_file</code> reads.</td>
              </tr>
              <tr>
                <td><strong>Task 4: Multi-Hop Inheritance &amp; Strategy Realization</strong></td>
                <td class="cell-win">100% (13 + 5 + 8 = 26 classes)</td>
                <td class="cell-win">100% (13 + 5 + 8 = 26 classes)</td>
                <td><strong>Tie on accuracy:</strong> Solved on Turn 3 via <code>(:Type)-[:INHERITS_FROM|IMPLEMENTS*1..5]-&gt;(:Type)</code>.</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band" style="border-bottom: none;">
      <div class="wrap">
        <div id="prompts" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">
          <div class="prompt-stack-head">
            <h2 class="prompt-stack-title">3. Reproducibility: symmetric prompts &amp; agent system instructions.</h2>
            <span class="prompt-stack-note">Click any drawer below to expand verbatim prompt text</span>
          </div>
          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Task Prompt</span>
                <span>prompts/task-prompt.md: Shared 4-Part Cross-Service Audit Task Given Identically to Both Agents</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/02-enterprise-microservices-deep-audit/prompts/task-prompt.md">Perform a comprehensive, cross-service architectural audit on the enterprise multi-repo microservices workspace (\`src/\` contains 320+ independent microservice repositories and 90+ shared library repositories across TypeScript/NestJS and Go). Answer all four architectural questions below with 100% completeness (do not guess or omit items; provide exact symbol/class/function names and relative file paths using forward slashes \`/\`):

1. **Cross-Service Database Table Persistence Coupling (Shared ORM Tables)**:
   Identify every database table (\`Table\`) in the workspace that has **3 or more distinct ORM entity classes (\`@Entity\` / model classes)** mapped/persisted to it across different services or libraries.
   For each such table, provide:
   - The exact table name
   - The total count of distinct entity classes mapped to it
   - Every mapped entity class name and its relative file path

2. **Cross-Service Synchronous Outbound Call Fan-In (\`SERVICE_CALL\`)**:
   Identify every caller service, function/method name, and relative file path across the workspace that makes an outbound synchronous service call (\`linkGenerator\` / HTTP client service call) to any of these 5 internal target services:
   - \`svc-worker-core\`
   - \`svc-alert-notifier\`
   - \`svc-network-telemetry\`
   - \`svc-exchange-hub\`
   - \`svc-pricing-engine\`
   Group your results by target service.

3. **Polyglot Asynchronous Messaging &amp; Queue Topology (TypeScript &amp; Go)**:
   For each of the following 5 messaging topics / queue channels across the TypeScript and Go services:
   - \`topic-routing-rule-updated\`
   - \`PUB_SUB_PARTNER_NETWORK_TOPIC\`
   - \`REALTIME_BID_CACHE_QUEUE\`
   - \`TelemetryImpressionTopic\` (\`ImpressionTopic\`)
   - \`TelemetryConversionTopic\` (\`ConversionTopic\`)
   Identify every function/method name and its declared relative file path that:
   (a) **Publishes** messages/events to the topic, and
   (b) **Subscribes / listens** to messages/events from the topic.

4. **Multi-Hop Inheritance &amp; Strategy Realization Across Microservices**:
   List every class/type and its relative file path across the workspace that:
   (a) Inherits (directly or transitively) from \`BaseEventController\`
   (b) Implements the \`ICloudPubSubService\` interface
   (c) Implements the \`IOptimizationCampaignStrategy\` interface

&gt; **Confidentiality Note**: All proprietary service, table, topic, class, and interface identifiers in this benchmark artifact have been systematically anonymized to preserve commercial confidentiality while maintaining a 1-to-1 structural correspondence with the underlying enterprise multi-repo workspace.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--win">System Prompt (ce)</span>
                <span>prompts/graph-agent.md: Symmetric System Instructions for CodeExplorer Agent (Zero Schema Hints)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/02-enterprise-microservices-deep-audit/prompts/graph-agent.md"># Agent System Instructions

You are an expert software architect and researcher analyzing a large enterprise polyglot multi-repo microservices workspace (\`324\` independent service repositories, \`93\` shared library repositories, \`13,782\` source files across TypeScript/NestJS, Go, and SQL).
You must answer the user's architectural questions with 100% accuracy and completeness based on the actual codebase, providing exact symbol names and relative file paths.

CRITICAL BENCHMARK RULES:
1. You have access to the CodeExplorer CLI (\`ce\`) via \`run_command\` (which queries the pre-indexed \`.codeexplorer/graph.db\` semantic graph) and \`view_file\` to inspect source files when needed.
2. To discover available \`ce\` commands or inspect the graph schema (node labels, properties, and relationship types), use \`ce --help\`, \`ce taxonomy\`, or \`ce status\`.
3. Do NOT modify or create any files inside the repository.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--cool">System Prompt (ripgrep)</span>
                <span>prompts/baseline-agent.md: Symmetric System Instructions for ripgrep Baseline Agent</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/02-enterprise-microservices-deep-audit/prompts/baseline-agent.md"># Agent System Instructions

You are an expert software architect and researcher analyzing a large enterprise polyglot multi-repo microservices workspace (\`324\` independent service repositories, \`93\` shared library repositories, \`13,782\` source files across TypeScript/NestJS, Go, and SQL).
You must answer the user's architectural questions with 100% accuracy and completeness based on the actual codebase, providing exact symbol names and relative file paths.

CRITICAL BENCHMARK RULES:
1. You have access to standard CLI search commands (\`rg\` / \`ripgrep\`, \`git grep\`, \`Get-ChildItem\`, \`Select-String\`, or custom shell/Python scripts) via \`run_command\`, and \`view_file\` to inspect source files.
2. You are STRICTLY FORBIDDEN from running \`ce\`, \`ce.exe\`, \`codeexplorer\`, or accessing \`.codeexplorer/graph.db\` (always pass \`-g "!.codeexplorer/**"\` if needed).
3. Do NOT modify or create any files inside the repository.</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`},"/benchmarks/03-code-explorer-vs-codebase-memory-mcp":{routePath:"/benchmarks/03-code-explorer-vs-codebase-memory-mcp",pageKind:"benchmark-case",title:"Case Study 03: CodeExplorer vs codebase-memory-mcp (CBM) on twenty & immich",description:"Deterministic benchmark comparing CodeExplorer (v2.3.1, Native Rust) and codebase-memory-mcp (v0.13.0) across cold indexing, 371 ground-truth items (seed=42), and MCP server latency on twenty (2.49M LOC) and immich (461k LOC).",canonical:"https://code-explorer.app/benchmarks/03-code-explorer-vs-codebase-memory-mcp",ogUrl:"https://code-explorer.app/benchmarks/03-code-explorer-vs-codebase-memory-mcp",ogTitle:"Case Study 03: CodeExplorer vs codebase-memory-mcp (CBM) on twenty & immich",ogDescription:"Deterministic benchmark comparing CodeExplorer (v2.3.1, Native Rust) and codebase-memory-mcp (v0.13.0) across cold indexing, 371 ground-truth items (seed=42), and MCP server latency on twenty (2.49M LOC) and immich (461k LOC).",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 03: CodeExplorer vs codebase-memory-mcp</span>
          </div>
          <span class="measured">twenty (2.49M LOC) &amp; immich (461k LOC)</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 03: CodeExplorer vs codebase-memory-mcp (CBM).</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Head-to-head indexer and MCP server comparison on twenty and immich: how accurately each engine extracts routes, function calls, inheritance, queues, and database tables across 371 source-verified items.
            </p>
            <div class="hero-controls">
              <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/03-code-explorer-vs-codebase-memory-mcp/scripts" target="_blank" rel="noopener" class="btn btn--primary">Inspect Evaluation Scripts</a>
              <a href="#prompts" class="btn">Inspect Queries &amp; Spec</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs03.card_group_a">100% vs 50%</span>
            <h2 class="panel-title">Basic Code &amp; Call Graph</h2>
            <p class="panel-copy">Across 130 basic items supported by both tools (routes, HTTP calls, DI method calls, class inheritance): ce scored 130/130 vs CBM 65/130 (8 wins, 0 ties, 0 losses).</p>
            <code class="panel-code">130 / 130 vs 65 / 130</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs03.card_group_b">~98%</span>
            <h2 class="panel-title">Queues, DB Tables &amp; SQL</h2>
            <p class="panel-copy">Across 241 queue, ORM table, SQL lineage, and sub-project items: ce matched 235/241 (96.8% on twenty, 98.3% on immich) via zero-hack static analysis. CBM does not model these.</p>
            <code class="panel-code">235 / 241 verified items</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool">~2 ms</span>
            <h2 class="panel-title">Cypher Query Latency</h2>
            <p class="panel-copy">Single-shot warm Cypher round-trip in ce (2.1 ms on immich, 1.9 ms on twenty) vs 46.4 to 67.9 ms in CBM over persistent JSON-RPC stdio.</p>
            <code class="panel-code">22× to 36× faster Cypher query</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs03.card_scan">36s vs 92s</span>
            <h2 class="panel-title">Faster Cold Indexing</h2>
            <p class="panel-copy">ce indexed both repos faster with lower RAM and smaller DBs: 4.8s vs 15.9s on immich (~3.3×) and 36.4s vs 92.1s on twenty (~2.5×).</p>
            <code class="panel-code">4.8s / 36.4s vs 15.9s / 92.1s</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs03.participants_html">Tested participants:<br>
          1. CodeExplorer (ce): v2.3.1 (Native Rust, SQLite + Cypher, 19 MCP tools)<br>
          2. codebase-memory-mcp (CBM): v0.13.0 (win32-x64 Go + SQLite binary, 17 MCP tools)<br>
          3. Target Repositories: twentyhq/twenty (commit 12e8fae4, 24,527 files, 2.49M LOC) &amp; immich-app/immich (commit 2153d22f, 3,205 files, 461k LOC)</div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Graph completeness: basic code vs full architecture.</h2>
          <p class="band-lede">
            CBM indexes files, classes, routes, and function calls, whereas CodeExplorer also extracts message queues, ORM database tables, and SQL read/write queries. To keep the comparison fair, we separate the 371 verified items into Basic Code (130 items supported by both tools) and Architecture, DB &amp; Queues (241 items supported only by CodeExplorer).
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Group A: Basic Code &amp; Call Graph (130 Verified Items Supported by Both Tools, seed=42)</span>
            <span class="measured">ce: 8 Wins, 0 Ties, 0 Losses vs CBM</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>What Was Tested</th>
                <th>Repo</th>
                <th>Sample Size</th>
                <th>CodeExplorer</th>
                <th>CBM</th>
                <th>Why the Scores Differ</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Incoming HTTP &amp; GraphQL Endpoints (<code>C1</code>)</td>
                <td><code>twenty</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-loss">0% (0/20)</td>
                <td><code>ce</code> indexes NestJS GraphQL <code>@Resolver</code> operations and template-literal controller routes.</td>
              </tr>
              <tr>
                <td>Incoming HTTP &amp; FastAPI Endpoints (<code>C1</code>)</td>
                <td><code>immich</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-num">90% (18/20)</td>
                <td><code>ce</code> resolves TypeScript enum route prefixes (<code>@Controller(RouteKey.Asset)</code>).</td>
              </tr>
              <tr>
                <td>Outbound HTTP Client Calls (<code>C2</code>)</td>
                <td><code>twenty</code></td>
                <td class="cell-num">12</td>
                <td class="cell-win">100% (12/12)</td>
                <td class="cell-num">25% (3/12)</td>
                <td><code>ce</code> slices helper-object URLs (<code>unpkg.com</code>), factory-injected <code>baseURL</code>s (<code>www.google.com</code>), and config defaults (<code>twenty.com</code>, <code>registry.npmjs.org</code>, <code>api.github.com</code>), binding runtime-only calls to <code>ArbitraryInternetResource</code>.</td>
              </tr>
              <tr>
                <td>Outbound HTTP Client Calls (<code>C2</code>)</td>
                <td><code>immich</code></td>
                <td class="cell-num">6</td>
                <td class="cell-win">100% (6/6)</td>
                <td class="cell-loss">0% (0/6)</td>
                <td><code>ce</code> resolves cross-language FastAPI routes (<code>GET:/ping</code>, <code>POST:/predict</code>) by server uniqueness, slices nested <code>getEnv()</code> branches into <code>version.immich.cloud</code> &amp; <code>version.dev.immich.cloud</code>, and captures runtime-only <code>fetch</code> via <code>ArbitraryInternetResource</code>.</td>
              </tr>
              <tr>
                <td>Function &amp; DI Service Call Graph (<code>C6</code>)</td>
                <td><code>twenty</code></td>
                <td class="cell-num">12</td>
                <td class="cell-win">100% (12/12)</td>
                <td class="cell-num">92% (11/12)</td>
                <td><code>CBM</code> misses calls on constructor-injected TypeScript service fields across files.</td>
              </tr>
              <tr>
                <td>Function &amp; DI Service Call Graph (<code>C6</code>)</td>
                <td><code>immich</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-num">85% (17/20)</td>
                <td><code>ce</code> links NestJS constructor DI properties to target class methods.</td>
              </tr>
              <tr>
                <td>Class Inheritance &amp; <code>implements</code> (<code>C7</code>)</td>
                <td><code>twenty</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-num">65% (13/20)</td>
                <td><code>ce</code> links cross-package base classes, workspace mixin factory bases, and external <code>ImportedType</code> interfaces (<code>MigrationInterface</code> from <code>typeorm</code>).</td>
              </tr>
              <tr>
                <td>Class Inheritance &amp; Mixins (<code>C7</code>)</td>
                <td><code>immich</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-loss">15% (3/20)</td>
                <td><code>ce</code> materializes external <code>ImportedType</code> bases linked to their <code>Package</code> (<code>CommandRunner</code> from <code>nest-commander</code> and <code>createZodDto</code> from <code>nestjs-zod</code>).</td>
              </tr>
              <tr class="row-total">
                <td>Group A Total: Basic Code &amp; Call Graph</td>
                <td>Both</td>
                <td class="cell-num">130</td>
                <td class="cell-win">100% (130/130)</td>
                <td class="cell-num">50% (65/130)</td>
                <td>On <code>twenty</code>: 100% (64/64) vs 42% (27/64). On <code>immich</code> (66 GT): <code>ce</code> 100% (66/66) vs <code>CBM</code> 58% (38/66).</td>
              </tr>
              <tr class="row-total">
                <td>Group B Total: Queues, DB Tables &amp; SQL Lineage</td>
                <td>Both</td>
                <td class="cell-num">241</td>
                <td class="cell-win">97.5% (235/241)</td>
                <td class="cell-loss">Not modeled (0/241)</td>
                <td>96.8% on <code>twenty</code> (120/124) and 98.3% on <code>immich</code> (115/117): BullMQ producers &amp; consumers (including generic wrapper/metadata-reflection propagation), TypeORM/Kysely tables, SQL read/write lineage, and sub-projects.</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. Cold indexing speed, disk size, and memory.</h2>
          <p class="band-lede">
            On Native Rust v2, CodeExplorer beats CBM on cold indexing speed, peak RAM, and SQLite DB size across both repositories: ~3.3× faster on immich (3,205 files) and ~2.5× faster on twenty (24,527 files), while running the full Layer 1 to 5 semantic pipeline.
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Cold Indexing Performance on twenty (24,527 files) &amp; immich (3,205 files)</span>
            <span class="measured">Identical Windows Workstation</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Metric</th>
                <th>Repo</th>
                <th>CodeExplorer</th>
                <th>CBM</th>
                <th>Winner &amp; Notes</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Cold Index Wall Time</td>
                <td><code>immich</code> (3.2k files)</td>
                <td class="cell-win">4.77 s</td>
                <td class="cell-num">15.91 s</td>
                <td><strong>ce (3.34× faster)</strong></td>
              </tr>
              <tr>
                <td>Cold Index Wall Time</td>
                <td><code>twenty</code> (24.5k files)</td>
                <td class="cell-win">36.38 s (Layer 1 to 5 pipeline)</td>
                <td class="cell-num">92.11 s (Layer 1 to 3 pipeline)</td>
                <td><strong>ce (2.53× faster)</strong></td>
              </tr>
              <tr>
                <td>SQLite Database Size on Disk</td>
                <td><code>immich</code> / <code>twenty</code></td>
                <td class="cell-win">67.2 MB / 449.7 MB</td>
                <td class="cell-loss">225.1 MB / 738.7 MB</td>
                <td><strong>ce (3.35× smaller on immich; 1.64× smaller on twenty)</strong></td>
              </tr>
              <tr>
                <td>Peak Working Set (RAM)</td>
                <td><code>immich</code> / <code>twenty</code></td>
                <td class="cell-win">409.3 MB / 1,993.9 MB</td>
                <td class="cell-num">656.7 MB / 2,351.6 MB</td>
                <td><strong>ce (1.60× lower RAM on immich; 1.18× lower on twenty)</strong></td>
              </tr>
              <tr>
                <td>Parse Warnings</td>
                <td><code>immich</code> / <code>twenty</code></td>
                <td class="cell-win">0 warnings / 0 warnings</td>
                <td class="cell-loss">4.4% partial + 4 unusable / 0.5% partial + 1 unusable</td>
                <td><strong>ce (0 parse failures)</strong></td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">3. MCP server latency &amp; tool trade-offs.</h2>
          <p class="band-lede">
            Single-shot JSON-RPC round-trip measurements over persistent stdio sessions (results/mcp-benchmark.json).
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Single-Shot Warm JSON-RPC Latency (immich / twenty)</span>
            <span class="measured">ce (19 tools) vs CBM (17 tools)</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>MCP Operation</th>
                <th>CodeExplorer (immich / twenty)</th>
                <th>CBM (immich / twenty)</th>
                <th>Winner &amp; Notes</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Cold MCP Startup (<code>initialize</code>)</td>
                <td class="cell-win">10.4 ms / 12.9 ms (6.9 MB RSS)</td>
                <td class="cell-loss">3,433.9 ms / 3,410.7 ms (28.0 to 28.9 MB RSS)</td>
                <td><strong>ce 264× to 330× faster</strong> cold MCP init with 4× lower RSS.</td>
              </tr>
              <tr>
                <td>Architecture Overview (<code>get_architecture_map</code> / <code>get_architecture</code>)</td>
                <td class="cell-win">11.7 ms (14.0 KB) / 12.1 ms (30.4 KB)</td>
                <td class="cell-num">110.1 ms (2.9 KB) / 266.2 ms (5.6 KB)</td>
                <td><strong>ce 9.4× faster on immich, 22.0× faster on twenty</strong> while mapping sub-projects, DBs, ingress &amp; egress.</td>
              </tr>
              <tr>
                <td>Graph Schema / Taxonomy (1st / Cached)</td>
                <td class="cell-win">2.8 ms (1.7 ms cached) / 2.2 ms (1.8 ms cached)</td>
                <td class="cell-num">34.3 ms (48.1 ms 2nd) / 71.2 ms (74.5 ms 2nd)</td>
                <td><strong>ce 12× to 32× faster (28× to 41× cached)</strong> with compact ontology summary (8.5 to 9.0 KB vs 1.0 KB).</td>
              </tr>
              <tr>
                <td>Read-Only Cypher Query (<code>LIMIT 10</code>)</td>
                <td class="cell-win">2.1 ms (0.2 KB) / 1.9 ms (0.3 KB)</td>
                <td class="cell-num">46.4 ms (0.3 KB) / 67.9 ms (0.5 KB)</td>
                <td><strong>ce 22× to 36× faster</strong> on single-shot Cypher execution.</td>
              </tr>
              <tr>
                <td>Inbound Callers by Method Name (<code>validate</code>)</td>
                <td class="cell-win">2.8 ms (1.0 KB) / 2.8 ms (4.9 KB)</td>
                <td class="cell-loss">25.5 ms (15.6 KB ambiguous) / 31.3 ms (42.3 KB ambiguous)</td>
                <td><strong>ce 9.1× to 11.2× faster and resolves callers in 1 turn</strong>; <code>CBM</code> returns ambiguous candidates requiring a 2nd call.</td>
              </tr>
              <tr>
                <td>Symbol Lookup by Name (<code>AuthService</code>)</td>
                <td class="cell-win">4.3 ms (2.5 KB) / 4.7 ms (1.2 KB)</td>
                <td class="cell-num">66.9 ms (0.9 KB) / 110.1 ms (0.8 KB)</td>
                <td><strong>ce 15.6× to 23.4× faster</strong> on symbol lookup by name.</td>
              </tr>
              <tr>
                <td>File Outline (<code>auth.service.ts</code> / <code>auth.resolver.ts</code>)</td>
                <td class="cell-win">2.5 ms (10.9 KB) / 2.8 ms (14.9 KB)</td>
                <td class="cell-num">32.6 ms (3.9 KB) / 60.8 ms (6.7 KB)</td>
                <td><strong>ce 13.0× faster on immich, 21.7× faster on twenty</strong> on indexed file outline lookup.</td>
              </tr>
              <tr>
                <td>Unique Capabilities</td>
                <td class="cell-num">VS Code extension, 32+ CI gates (<code>ce gate</code>), data lineage (5.8 to 10.7 ms), test impact, <code>.ce/detectors</code></td>
                <td class="cell-num">Snapshot diffing (<code>compare_graphs</code>), OpenTelemetry overlay (<code>ingest_traces</code>), ADRs (<code>manage_adr</code>)</td>
                <td>Complementary tool surfaces beyond core graph queries.</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band" style="border-bottom: none;">
      <div class="wrap">
        <div id="prompts" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">
          <div class="prompt-stack-head">
            <h2 class="prompt-stack-title">4. Reproducibility: tested queries &amp; ground-truth specification.</h2>
            <span class="prompt-stack-note">Click any drawer below to expand verbatim queries</span>
          </div>
          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Group A Queries (C1, C2, C6, C7)</span>
                <span>scripts/evaluate_ce_vs_cbm.py: Exact Cypher Queries Executed on Both Tools (130 Basic Code Items)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block"># C1: Incoming HTTP / GraphQL / FastAPI Endpoints
# CodeExplorer (ce):
MATCH (e:Endpoint)-[:EXPOSED_BY]-&gt;(f:Function)
RETURN f.file_path, f.start_line, f.name, e.http_method, e.route_template

# codebase-memory-mcp (CBM):
MATCH (m)-[:HANDLES]-&gt;(r:Route)
RETURN m.file_path, m.start_line, m.name, r.name

# ------------------------------------------------------------------------------
# C2: Outbound Inter-Service &amp; External HTTP Calls
# CodeExplorer (ce):
MATCH (ext:ExternalService)-[r:CALLED_BY]-&gt;(f:Function)
WHERE COALESCE(ext.protocol, 'http') &lt;&gt; 'graphql'
RETURN f.file_path, COALESCE(r.line, f.start_line), f.name, COALESCE(ext.url, ext.name);

MATCH (f:Function)-[r:CALLS_ENDPOINT]-&gt;(ep:Endpoint)
WHERE COALESCE(ep.protocol, 'REST') &lt;&gt; 'GraphQL'
RETURN f.file_path, COALESCE(r.line, f.start_line), f.name, COALESCE(ep.route_template, ep.name);

# codebase-memory-mcp (CBM):
MATCH (a)-[:HTTP_CALLS]-&gt;(b)
RETURN a.file_path, a.start_line, a.name, b.name

# ------------------------------------------------------------------------------
# C6: Call Graph (Direct &amp; DI Service Method Callers)
# CodeExplorer (ce):
MATCH (caller:Function)-[:CALLS]-&gt;(callee:Function)
WHERE callee.name IN [&lt;target_methods&gt;]
OPTIONAL MATCH (enclosing:Function)-[:DECLARES]-&gt;(caller)
RETURN caller.file_path, COALESCE(enclosing.start_line, caller.start_line), COALESCE(enclosing.name, caller.name), callee.name

# codebase-memory-mcp (CBM):
MATCH (caller)-[:CALLS]-&gt;(callee)
WHERE callee.name = '&lt;target_method&gt;'
RETURN caller.file_path, caller.start_line, caller.name, callee.name

# ------------------------------------------------------------------------------
# C7: Class Inheritance &amp; Interface Implementation
# CodeExplorer (ce):
MATCH (c:Type)-[r:INHERITS_FROM|IMPLEMENTS]-&gt;(p)
RETURN c.file_path, c.start_line, c.name, type(r), p.name

# codebase-memory-mcp (CBM):
MATCH (c)-[r:INHERITS|IMPLEMENTS]-&gt;(p)
RETURN c.file_path, c.start_line, c.name, type(r), p.name</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--win">Group B Queries (C3 to C5, C8 to C11)</span>
                <span>scripts/evaluate_ce_vs_cbm.py: Queue, ORM Table, Data Lineage &amp; 6 Architectural Queries (241 Items)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block"># C3 &amp; C8: Message Queue Producers &amp; Consumers (BullMQ / @OnJob)
MATCH (t:Topic)-[:PUBLISHED_BY]-&gt;(f:Function)
RETURN f.file_path, f.start_line, f.name, t.name;

MATCH (t:Topic)-[:SUBSCRIBED_BY]-&gt;(m:Function)
RETURN m.file_path, m.start_line, m.name, t.name;

# C4 &amp; C10: Database Tables, Entities &amp; Schema Members
MATCH (t:Table) OPTIONAL MATCH (t)-[:IMPLEMENTED_BY]-&gt;(ent:Type)
RETURN COALESCE(ent.file_path, t.path), ent.start_line, COALESCE(ent.name, t.name), t.name;

MATCH (t:Table)-[:IMPLEMENTED_BY]-&gt;(ent:Type)-[:HAS_MEMBER]-&gt;(m:Member)
RETURN ent.file_path, m.start_line, m.name, t.name;

# C5: Code-to-Table Read/Write Lineage (TypeORM &amp; Kysely)
MATCH (q:Query)-[r:WRITES_TO|READS_FROM]-&gt;(t:Table)
OPTIONAL MATCH (q)-[:ACCESSED_BY]-&gt;(f:Function)
RETURN COALESCE(f.file_path, q.file_path), q.start_line, COALESCE(f.name, q.name), type(r), t.name;

# C9: Monorepo Services &amp; Sub-Projects
MATCH (p:Project) RETURN p.path, labels(p), p.name;

# C11: 6 End-to-End Architectural Queries (Single-Query Expressibility)
# Q1: Topics with producers but no consumers (or vice versa):
MATCH (t:Topic) WHERE NOT (t)-[:SUBSCRIBED_BY]-&gt;() OR NOT (t)-[:PUBLISHED_BY]-&gt;() RETURN t.name
# Q2: Pairs of projects sharing a database:
MATCH (p1:Project)-[:USES_DB]-&gt;(d:Database)&lt;-[:USES_DB]-(p2:Project) WHERE p1.name &lt; p2.name RETURN p1.name, p2.name, d.name
# Q3: Top written database tables:
MATCH (q:Query)-[:WRITES_TO]-&gt;(t:Table) RETURN t.name, count(q) AS writes ORDER BY writes DESC LIMIT 10
# Q4: Endpoints transitively writing to a database table within 1..4 call hops:
MATCH (e:Endpoint)-[:EXPOSED_BY]-&gt;(f:Function)-[:CALLS*1..4]-&gt;(w:Function)&lt;-[:DECLARED_IN]-(q:Query)-[:WRITES_TO]-&gt;(t:Table) RETURN e.name, t.name LIMIT 20
# Q5: Per-project endpoint and published topic counts:
MATCH (p:Project) OPTIONAL MATCH (p)-[:EXPOSES]-&gt;(e:Endpoint) OPTIONAL MATCH (p)-[:PUBLISHES_TO]-&gt;(tp:Topic) RETURN p.name, count(DISTINCT e), count(DISTINCT tp)
# Q6: End-to-end chain: Endpoint -&gt; Call Chain (0..3 hops) -&gt; Queue Publish -&gt; Queue Subscriber:
MATCH (e:Endpoint)-[:EXPOSED_BY]-&gt;(f:Function)-[:CALLS*0..3]-&gt;(pub:Function)&lt;-[:PUBLISHED_BY]-(t:Topic)-[:SUBSCRIBED_BY]-&gt;(sub) RETURN e.name, t.name, sub.name LIMIT 20</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--cool">Ground-Truth Spec</span>
                <span>groundtruth/patterns.md: Deterministic Ground-Truth Sampling Rules (seed = 42, 371 Items)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block">All patterns were verified against real source files in \`twentyhq/twenty\` (\`12e8fae471865e9dab60c0b0fd59f318505c804e\`) and \`immich-app/immich\` (\`2153d22f34349de690cd98890ee4c635808da638\`). Test files (\`*.spec.ts\`, \`*.test.ts\`, \`__tests__\`, \`test/\`, \`e2e/\`, \`fixtures/\`, \`test_*.py\`) are excluded across all categories. Stratified random sampling uses \`random.Random(42)\`.

- C1 (Incoming HTTP / GraphQL / FastAPI Endpoints): NestJS \`@Controller\` + \`@(Get|Post|Put|Patch|Delete)\`, NestJS GraphQL \`@Resolver\` + \`@(Query|Mutation|Subscription)\`, and Python FastAPI \`@(app|router).(get|post|put|delete|patch)\`.
- C2 (Outbound Inter-Service / External HTTP Calls): \`fetch(...)\`, \`axios.(get|post|put|delete|patch|request)\`, \`this.httpService.(get|post|...)\` (excluding IMAP \`imapClient.fetch\`).
- C3 &amp; C8 (Message Queues &amp; Async Jobs): \`twenty\` \`enum MessageQueue\` (27 queues), \`@InjectMessageQueue\` producers, \`@Processor\` + \`@Process\` consumers; \`immich\` \`enum QueueName\` (19 queues) &amp; \`enum JobName\`, \`jobRepository.queue\` producers, \`@OnJob\` consumers.
- C4 &amp; C10 (Database Tables &amp; Schema): \`twenty\` TypeORM \`@Entity\` + \`@Column\`/\`@ManyToOne\`/\`@OneToMany\`; \`immich\` \`@Table\` + \`@Column\`/\`@ForeignKeyColumn\`.
- C5 (Code-to-Table Lineage): \`twenty\` \`@InjectRepository\` / \`@InjectWorkspaceScopedRepository\` read (\`find*\`, \`count\`, \`createQueryBuilder\`) &amp; write (\`save\`, \`insert\`, \`update\`, \`delete\`, \`softDelete\`, \`upsert\`); \`immich\` Kysely \`selectFrom\` (read) &amp; \`insertInto\`/\`updateTable\`/\`deleteFrom\` (write).
- C6 (Call Graph): Deterministic sample of 10 service methods across \`*.service.ts\`, tracing non-test callers invoking \`this.&lt;serviceField&gt;.&lt;methodName&gt;(\` or \`this.&lt;methodName&gt;(\`.
- C7 (Inheritance &amp; Implementation): Top 5 base classes/interfaces with &ge;3 non-test classes matching \`export (abstract )?class &lt;Child&gt; (extends|implements) &lt;Parent&gt;\`.</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`},"/benchmarks/04-code-explorer-vs-graphify":{routePath:"/benchmarks/04-code-explorer-vs-graphify",pageKind:"benchmark-case",title:"Case Study 04: CodeExplorer vs Graphify on twenty & immich",description:"Deterministic benchmark comparing CodeExplorer (v2.3.1, Native Rust) and Graphify (v0.9.130) across cold indexing, 371 ground-truth items (seed=42), and MCP server latency on twenty (2.49M LOC) and immich (461k LOC).",canonical:"https://code-explorer.app/benchmarks/04-code-explorer-vs-graphify",ogUrl:"https://code-explorer.app/benchmarks/04-code-explorer-vs-graphify",ogTitle:"Case Study 04: CodeExplorer vs Graphify on twenty & immich",ogDescription:"Deterministic benchmark comparing CodeExplorer (v2.3.1, Native Rust) and Graphify (v0.9.130) across cold indexing, 371 ground-truth items (seed=42), and MCP server latency on twenty (2.49M LOC) and immich (461k LOC).",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 04: CodeExplorer vs Graphify</span>
          </div>
          <span class="measured">twenty (2.49M LOC) &amp; immich (461k LOC)</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 04: CodeExplorer vs Graphify.</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Head-to-head indexer and MCP server comparison on immich and twenty: cold indexing scalability, MCP startup latency, and graph completeness across 371 verified items.
            </p>
            <div class="hero-controls">
              <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/04-code-explorer-vs-graphify/scripts" target="_blank" rel="noopener" class="btn btn--primary">Inspect Evaluation Scripts</a>
              <a href="#prompts" class="btn">Inspect Queries &amp; MCP Calls</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind-html="cs04.card_speedup">~9.8× / ~19×</span>
            <h2 class="panel-title">Faster Cold Indexing</h2>
            <p class="panel-copy">4.8s vs 46.9s on immich (3.2k files), and 36.4s vs 691.5s (11m 31s) on twenty (24.5k files).</p>
            <code class="panel-code">SQLite vs NetworkX JSON</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs04.card_group_a">100% vs 37%</span>
            <h2 class="panel-title">Basic Code &amp; Call Graph</h2>
            <p class="panel-copy">Across 130 basic items on both repos: ce scored 130/130 vs Graphify 48/130 (immich 35%, twenty 39%).</p>
            <code class="panel-code">6 wins, 2 ties, 0 losses</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool" data-bind="cs04.card_group_b">~98%</span>
            <h2 class="panel-title">Queues, DB Tables &amp; SQL</h2>
            <p class="panel-copy">ce matched 235/241 items (96.8% on twenty, 98.3% on immich) via zero-hack static analysis. Graphify does not model these.</p>
            <code class="panel-code">235 / 241 verified items</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading">100% Tie</span>
            <h2 class="panel-title">Where Graphify Tied</h2>
            <p class="panel-copy">On Call Graph &amp; DI (C6), Graphify tied ce at 100% on both immich (20/20) and twenty (12/12).</p>
            <code class="panel-code">32/32 across both C6</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs04.participants_html">Tested participants:<br>
          1. CodeExplorer (ce): v2.3.1 (Native Rust, SQLite + Cypher, 19 MCP tools)<br>
          2. Graphify (graphifyy): v0.9.130 (Python 3.12, Tree-sitter + NetworkX --code-only, 13 MCP tools + 6 resources)<br>
          3. Target Repositories: twentyhq/twenty (commit 12e8fae4, 24,527 files, 2.49M LOC) &amp; immich-app/immich (commit 2153d22f, 3,205 files, 461k LOC)</div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Cold indexing &amp; scalability across repository sizes.</h2>
          <p class="band-lede">
            Both tools completed cleanly on both repos: ce finished ~9.8× faster on immich (4.77 s vs 46.87 s) and ~19× faster on twenty (36.38 s vs 691.48 s / 11m 31s; v0.9.130 resolved v0.9.104&rsquo;s &gt;45-minute stall on twenty).
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Cold Indexing Performance on immich (3,205 files) &amp; twenty (24,527 files)</span>
            <span class="measured">Deterministic --code-only mode</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Metric</th>
                <th>Repo</th>
                <th>CodeExplorer</th>
                <th>Graphify</th>
                <th>Outcome</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Cold Index Wall Time</td>
                <td><code>immich</code> (3.2k files)</td>
                <td class="cell-win">4.77 s (67.2 MB SQLite DB)</td>
                <td class="cell-loss">46.87 s (32.8 MB JSON / 55.3 MB dir)</td>
                <td><strong>ce 9.83× faster</strong></td>
              </tr>
              <tr>
                <td>Cold Index Wall Time</td>
                <td><code>twenty</code> (24.5k files)</td>
                <td class="cell-win">36.38 s (449.7 MB SQLite DB)</td>
                <td class="cell-loss">691.48 s / 11m 31s (362.6 MB JSON / 433.1 MB dir)</td>
                <td><strong>ce 19.01× faster</strong></td>
              </tr>
              <tr>
                <td>Peak Working Set (RAM)</td>
                <td><code>immich</code> / <code>twenty</code></td>
                <td class="cell-win">409.3 MB / 1,993.9 MB</td>
                <td class="cell-loss">1,100.1 MB / 3,138.0 MB</td>
                <td><strong>ce 2.69× lower RAM on immich and 1.57× lower RAM on twenty</strong></td>
              </tr>
              <tr>
                <td>Parse Warnings / Errors</td>
                <td><code>immich</code> / <code>twenty</code></td>
                <td class="cell-win">0 / 0 warnings</td>
                <td class="cell-loss">9 syntax + 213 empty / 14 incomplete + 3,470 empty</td>
                <td><strong>ce 0 parse failures</strong></td>
              </tr>
            </tbody>
          </table>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-md);">
          <strong>Methodological note on <code>--code-only</code> vs LLM synthesis:</strong> Graphify also offers an optional LLM pass for extracting <code>semantic</code> / <code>rationale</code> nodes from Markdown docs, PDFs, and images. This benchmark evaluates deterministic static code extraction (<code>--code-only</code>) so that every result measures the indexer itself rather than an external LLM&rsquo;s token budget or non-deterministic sampling.
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. Graph completeness: basic code vs full architecture.</h2>
          <p class="band-lede">
            Both tools completed indexing on both repositories, enabling full head-to-head recall evaluation across all 130 basic code items (Group A) and 241 L4/L5 architectural items (Group B).
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Group A: Basic Code (130 Items) &amp; Group B: Queues, DB Tables &amp; SQL (241 Items)</span>
            <span class="measured">ce: 6 Wins, 2 Ties, 0 Losses vs Graphify</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>What Was Tested</th>
                <th>Repo</th>
                <th>Sample Size</th>
                <th>CodeExplorer</th>
                <th>Graphify</th>
                <th>Why the Scores Differ</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Incoming HTTP &amp; FastAPI Endpoints (<code>C1</code>)</td>
                <td><code>immich</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-loss">0% (0/20 strict)</td>
                <td>Graphify emits decorator references without extracting route URLs or HTTP verbs.</td>
              </tr>
              <tr>
                <td>Outbound HTTP Client Calls (<code>C2</code>)</td>
                <td><code>immich</code></td>
                <td class="cell-num">6</td>
                <td class="cell-win">100% (6/6)</td>
                <td class="cell-loss">0% (0/6)</td>
                <td><code>ce</code> resolves cross-language FastAPI routes (<code>GET:/ping</code>, <code>POST:/predict</code>), slices nested <code>getEnv()</code> branches (<code>version.immich.cloud</code> / <code>version.dev.immich.cloud</code>), and captures runtime-only <code>fetch</code> via <code>ArbitraryInternetResource</code>; Graphify does not extract outbound HTTP calls.</td>
              </tr>
              <tr>
                <td>Function &amp; DI Service Call Graph (<code>C6</code>)</td>
                <td><code>immich</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-win">100% (20/20)</td>
                <td><strong>Tie at 100%</strong>: Graphify&rsquo;s TS extractor resolves constructor property types (<code>this.svc.method()</code>) on <code>immich</code>.</td>
              </tr>
              <tr>
                <td>Class Inheritance &amp; Mixins (<code>C7</code>)</td>
                <td><code>immich</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-loss">15% (3/20)</td>
                <td><code>ce</code> resolves external <code>ImportedType</code> bases &amp; mixins (<code>CommandRunner</code>, <code>createZodDto</code>) linked to their <code>Package</code>.</td>
              </tr>
              <tr>
                <td>Incoming HTTP &amp; GraphQL Endpoints (<code>C1</code>)</td>
                <td><code>twenty</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-loss">0% (0/20 strict)</td>
                <td>Graphify emits decorator references without extracting GraphQL operations or route templates.</td>
              </tr>
              <tr>
                <td>Outbound HTTP Client Calls (<code>C2</code>)</td>
                <td><code>twenty</code></td>
                <td class="cell-num">12</td>
                <td class="cell-win">100% (12/12)</td>
                <td class="cell-loss">0% (0/12)</td>
                <td>Graphify does not model outbound HTTP client calls.</td>
              </tr>
              <tr>
                <td>Function &amp; DI Service Call Graph (<code>C6</code>)</td>
                <td><code>twenty</code></td>
                <td class="cell-num">12</td>
                <td class="cell-win">100% (12/12)</td>
                <td class="cell-win">100% (12/12)</td>
                <td><strong>Tie at 100%</strong>: Graphify v0.9.130 resolves TS constructor DI calls on <code>twenty</code> as well.</td>
              </tr>
              <tr>
                <td>Class Inheritance &amp; <code>implements</code> (<code>C7</code>)</td>
                <td><code>twenty</code></td>
                <td class="cell-num">20</td>
                <td class="cell-win">100% (20/20)</td>
                <td class="cell-num">65% (13/20)</td>
                <td><code>ce</code> additionally resolves workspace mixin factory bases and external <code>ImportedType</code> interfaces (<code>MigrationInterface</code>).</td>
              </tr>
              <tr class="row-total">
                <td>Group A Combined Total (<code>immich</code> + <code>twenty</code>)</td>
                <td>Both</td>
                <td class="cell-num">130</td>
                <td class="cell-win">100% (130/130)</td>
                <td class="cell-num">37% (48/130)</td>
                <td>6 wins, 2 ties, 0 losses (<code>immich</code> 35% [23/66], <code>twenty</code> 39% [25/64]).</td>
              </tr>
              <tr class="row-total">
                <td>Group B Total: Queues, DB Tables &amp; SQL Lineage</td>
                <td>Both</td>
                <td class="cell-num">241</td>
                <td class="cell-win">97.5% (235/241)</td>
                <td class="cell-loss">Not modeled (0/241)</td>
                <td>96.8% on <code>twenty</code> (120/124) and 98.3% on <code>immich</code> (115/117) via generic wrapper, DI-token, and metadata-reflection resolution; Graphify parses raw <code>.sql</code> DDL only.</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">3. MCP server latency &amp; tool trade-offs on immich &amp; twenty.</h2>
          <p class="band-lede">
            Because Graphify loads graph.json into an in-memory Python NetworkX graph on startup, cold MCP initialization takes 3.2 s (170 MB &rarr; 253 MB RSS) on immich and 21.0 s (708 MB &rarr; 1,073 MB RSS) on twenty vs 10.4 to 12.9 ms (6.9 MB RSS) for ce&rsquo;s native Rust SQLite engine.
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>MCP Server Startup &amp; Query Latency (immich / twenty)</span>
            <span class="measured">ce (19 tools) vs Graphify (13 tools + 6 resources)</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>MCP Operation</th>
                <th>CodeExplorer</th>
                <th>Graphify</th>
                <th>Notes</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Cold MCP Init (<code>initialize</code>)</td>
                <td class="cell-win">10.4 ms / 12.9 ms (6.9 MB RSS)</td>
                <td class="cell-loss">3,161.4 ms (170 MB) / 21,001.0 ms (708 MB &rarr; 1,073 MB RSS)</td>
                <td><strong>ce 304× faster on immich (25× less RAM) and 1,628× faster on twenty (~100× less RAM)</strong>.</td>
              </tr>
              <tr>
                <td>Architecture / Hub Overview (<code>get_architecture_map</code> / <code>god_nodes</code>)</td>
                <td class="cell-win">11.7 ms / 12.1 ms (14.0 KB / 30.4 KB)</td>
                <td class="cell-num">78.5 ms / 202.8 ms (top 20 high-degree nodes)</td>
                <td><strong>ce 6.7× faster on immich, 16.8× faster on twenty</strong> while mapping sub-projects, DBs, ingress &amp; egress.</td>
              </tr>
              <tr>
                <td>Graph Schema / Stats (1st / Cached)</td>
                <td class="cell-win">2.8 ms (1.7 ms cached) / 2.2 ms (1.8 ms cached)</td>
                <td class="cell-loss">72.2 ms (76.6 ms 2nd) / 302.1 ms (290.7 ms 2nd)</td>
                <td><strong>ce 26× to 45× faster on immich, 137× to 162× on twenty</strong>; <code>graph_stats</code> spawns <code>git rev-parse</code> on every call.</td>
              </tr>
              <tr>
                <td>Symbol Lookup by Name / ID (<code>AuthService</code>)</td>
                <td class="cell-win">4.3 ms / 4.7 ms by name</td>
                <td class="cell-num">4.8 ms (<code>Ambiguous: 5 nodes</code>, 2.1 ms by ID) / 12.5 ms</td>
                <td><strong>ce faster and resolves in 1 turn</strong>; Graphify returns ambiguous candidates unless given an exact slug ID.</td>
              </tr>
              <tr>
                <td>Multi-Token Search (<code>authentication token validate</code>)</td>
                <td class="cell-win">42.1 ms on immich (FTS5 hybrid search)</td>
                <td class="cell-loss">432.6 ms (immich) / 3,214.4 ms (twenty)</td>
                <td><strong>ce 10.3× faster on immich</strong> via SQLite FTS5 (Graphify takes 3.2 s on twenty).</td>
              </tr>
              <tr>
                <td>Inbound Callers by Name / ID (<code>validate</code>)</td>
                <td class="cell-win">2.8 ms / 2.8 ms by name</td>
                <td class="cell-num">2.6 ms (<code>Ambiguous: 6 nodes</code>, 2.2 ms by ID) / 2.2 ms</td>
                <td><strong>ce faster and resolves callers in 1 turn</strong>; Graphify needs disambiguation to 1 node ID first.</td>
              </tr>
              <tr>
                <td>Unique Capabilities</td>
                <td class="cell-num">Cypher queries (1.9 to 2.1 ms), DB &amp; queue lineage, 32+ CI gates, Leiden clusters, VS Code extension</td>
                <td class="cell-num">Leiden community clustering, Obsidian vault export, D3 HTML export, <code>triage_prs</code></td>
                <td>Different primary design goals (architecture &amp; CI governance vs knowledge-graph clustering &amp; visualization).</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep" style="border-bottom: none;">
      <div class="wrap">
        <div id="prompts" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">
          <div class="prompt-stack-head">
            <h2 class="prompt-stack-title">4. Reproducibility: tested queries, MCP payloads &amp; ground-truth spec.</h2>
            <span class="prompt-stack-note">Click any drawer below to expand verbatim queries</span>
          </div>
          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Queries &amp; Matchers</span>
                <span>scripts/eval_ce_vs_graphify.py: Exact Cypher Queries (ce) &amp; NetworkX Graph Extraction Rules (Graphify)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block"># CodeExplorer (ce v2.3.1) Cypher Queries:
# C1 (Endpoints):
MATCH (e:Endpoint)-[:EXPOSED_BY]-&gt;(f:Function) RETURN f.file_path, f.start_line, f.name, e.http_method, e.route_template
# C2 (Outbound HTTP):
MATCH (ext:ExternalService)-[r:CALLED_BY]-&gt;(f:Function) WHERE COALESCE(ext.protocol, 'http') &lt;&gt; 'graphql' RETURN f.file_path, COALESCE(r.line, f.start_line), f.name, COALESCE(ext.url, ext.name)
# C3 &amp; C8 (Queues / Topics):
MATCH (t:Topic)-[:PUBLISHED_BY]-&gt;(f:Function) RETURN f.file_path, f.start_line, f.name, t.name;
MATCH (t:Topic)-[:SUBSCRIBED_BY]-&gt;(m:Function) RETURN m.file_path, m.start_line, m.name, t.name
# C4 &amp; C10 (ORM Tables &amp; Schema):
MATCH (t:Table) OPTIONAL MATCH (t)-[:IMPLEMENTED_BY]-&gt;(ent:Type) RETURN COALESCE(ent.file_path, t.path), ent.start_line, COALESCE(ent.name, t.name), t.name
# C5 (Read/Write Lineage):
MATCH (q:Query)-[r:WRITES_TO|READS_FROM]-&gt;(t:Table) OPTIONAL MATCH (q)-[:ACCESSED_BY]-&gt;(f:Function) RETURN COALESCE(f.file_path, q.file_path), q.start_line, COALESCE(f.name, q.name), type(r), t.name
# C6 (Call Graph &amp; DI Callers):
MATCH (caller:Function)-[:CALLS]-&gt;(callee:Function) WHERE callee.name IN [&lt;target_methods&gt;] OPTIONAL MATCH (enclosing:Function)-[:DECLARES]-&gt;(caller) RETURN caller.file_path, COALESCE(enclosing.start_line, caller.start_line), COALESCE(enclosing.name, caller.name), callee.name
# C7 (Inheritance &amp; implements):
MATCH (c:Type)-[r:INHERITS_FROM|IMPLEMENTS]-&gt;(p) RETURN c.file_path, c.start_line, c.name, type(r), p.name

# ------------------------------------------------------------------------------
# Graphify (v0.9.130) graph.json Node &amp; Link Extraction (eval_ce_vs_graphify.py):
# - Cold indexing command: \`python -m graphify extract &lt;repo_path&gt; --code-only --force\`
# - C6 (Call Graph): Links in \`graph.json["links"]\` where \`relation == "calls"\`, matching source function \`(source_file, source_line, label)\` and target method \`.label.split(".")[-1]\`.
# - C7 (Inheritance &amp; implements): Links in \`graph.json["links"]\` where \`relation in ("inherits", "implements")\`, matching child class \`(source_file, source_line, label)\` and parent class/interface label.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--win">MCP JSON-RPC Suite</span>
                <span>scripts/bench_mcp_graphify.py: Exact MCP Tool Invocations Benchmarked Over Persistent stdio</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block"># 1. Graph Schema / Stats
# CodeExplorer (\`ce mcp --workspace &lt;repo&gt; --quiet\`):
{"name": "get_taxonomy", "arguments": {}}
# Graphify (\`python -m graphify.serve graphify-out/graph.json\`):
{"name": "graph_stats", "arguments": {}}

# 2. Multi-Token Semantic / BFS Search
# CodeExplorer:
{"name": "find_symbol", "arguments": {"name": "authentication token validate", "searchMode": "hybrid", "limit": 15}}
# Graphify:
{"name": "query_graph", "arguments": {"question": "authentication token validate", "depth": 2}}

# 3. Direct Symbol Lookup
# CodeExplorer:
{"name": "find_symbol", "arguments": {"name": "AuthService"}}
# Graphify:
{"name": "get_node", "arguments": {"label": "AuthService"}}

# 4. Inbound Callers by Method Name
# CodeExplorer:
{"name": "get_callers", "arguments": {"target": "validate"}}
# Graphify:
{"name": "get_neighbors", "arguments": {"label": "validate", "relation_filter": "calls"}}

# 5. Call Chain / Shortest Path + Cypher Query
# CodeExplorer:
{"name": "get_call_chain", "arguments": {"startFunction": "login", "endFunction": "validate"}}
{"name": "execute_custom_read_cypher", "arguments": {"query": "MATCH (n:Function) RETURN n.name LIMIT 10"}}
# Graphify:
{"name": "shortest_path", "arguments": {"source": "&lt;login_node_id&gt;", "target": "&lt;validate_node_id&gt;", "undirected": true}}</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--cool">Ground-Truth Spec</span>
                <span>groundtruth/patterns.md: Deterministic Ground-Truth Sampling Rules (seed = 42, 371 Items)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block">Identical 371 ground-truth items (\`seed = 42\`) used in Case Study 03 across \`twentyhq/twenty\` (\`12e8fae471865e9dab60c0b0fd59f318505c804e\`) and \`immich-app/immich\` (\`2153d22f34349de690cd98890ee4c635808da638\`):
- Group A (130 Basic Code Items across L1 to L3): C1 Incoming Endpoints (40), C2 Outbound HTTP Calls (18), C6 Call Graph &amp; DI Callers (32), C7 Class Inheritance &amp; Interface Implementation (40).
- Group B (241 Architectural Items across L4 to L5): C3 Queue Producers &amp; Consumers (70), C4 ORM Tables (40), C5 Code-to-Table Read/Write Lineage (40), C8 Topic Resolution (37), C9 Services &amp; Topology Edges (14), C10 Table Columns &amp; Relations (28), C11 End-to-End Architectural Queries (12).</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`},"/benchmarks/05-polyglot-architecture-and-blast-radius":{routePath:"/benchmarks/05-polyglot-architecture-and-blast-radius",pageKind:"benchmark-case",title:"Case Study 05: OrchardCore Modular .NET Audit (CodeExplorer vs ripgrep)",description:"",canonical:"https://code-explorer.app/benchmarks/05-polyglot-architecture-and-blast-radius",ogUrl:"https://code-explorer.app/benchmarks/05-polyglot-architecture-and-blast-radius",ogTitle:"Case Study 05: OrchardCore Modular .NET Audit (CodeExplorer vs ripgrep)",ogDescription:"",mainHtml:'<section class="hero-stage">\n      <div class="wrap">\n        <div class="crumb-bar">\n          <div class="crumb-trail">\n            <a href="/benchmarks">Benchmarks Catalog</a>\n            <span>/</span>\n            <span class="tone-ink">Case Study 05: OrchardCore Modular .NET Audit</span>\n          </div>\n          <span class="measured" data-bind="cs05.crumb_scale">334 projects, 7,837 files</span>\n        </div>\n\n        <div class="hero-top">\n          <div>\n            <h1 class="hero-title">Case Study 05: OrchardCore modular .NET monolith audit (ce vs ripgrep).</h1>\n          </div>\n          <div class="hero-aside">\n            <p class="hero-lede">\n              Paired A/B agent benchmark on OrchardCMS/OrchardCore (open-source modular .NET CMS &amp; framework with 334 projects and 7,837 files). Measures how an AI agent resolves AppSec authorization invariants, YesSql.ISession boundary violations, cross-module PublishedAsync pipelines, and IContentManager blast radius.\n            </p>\n            <div class="hero-controls">\n              <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/05-polyglot-architecture-and-blast-radius/results" target="_blank" rel="noopener" class="btn btn--primary">Inspect Outputs &amp; metrics.json</a>\n              <a href="#prompts" class="btn">Inspect Tested Prompts</a>\n            </div>\n          </div>\n        </div>\n\n        <div class="panels panels--4" style="margin-top: var(--space-xl);">\n          <div class="panel panel--sunken">\n            <span class="reading tone-ok" data-bind="cs05.card_speedup">~2.5×</span>\n            <h2 class="panel-title">Shorter Time to Answer</h2>\n            <p class="panel-copy" data-bind-html="cs05.card_speed_copy">4m 25s with CodeExplorer vs 11m 04s with ripgrep + view_file across 334 projects.</p>\n            <code class="panel-code" data-bind="cs05.card_turns_footer">92 turns / 184 steps vs 193 turns / 389 steps</code>\n          </div>\n          <div class="panel panel--sunken">\n            <span class="reading tone-accent" data-bind="cs05.card_tokens">~4.1×</span>\n            <h2 class="panel-title">Fewer Input Tokens</h2>\n            <p class="panel-copy" data-bind-html="cs05.card_tokens_copy">~3.9M cumulative input tokens with CodeExplorer vs ~16.1M with ripgrep (~2.9× lower API cost).</p>\n            <code class="panel-code" data-bind="cs05.card_cost_footer">$0.65 vs $1.91 (~1.9× less tool output)</code>\n          </div>\n          <div class="panel panel--sunken">\n            <span class="reading tone-cool" data-bind="cs05.card_reads">~3.3×</span>\n            <h2 class="panel-title">Fewer File Reads</h2>\n            <p class="panel-copy" data-bind-html="cs05.card_reads_copy">36 view_file reads (31 C# files + 5 schema/spill reads) vs 117 C# reads by ripgrep.</p>\n            <code class="panel-code" data-bind="cs05.card_reads_footer">287 KB vs 560 KB tool output</code>\n          </div>\n          <div class="panel panel--sunken">\n            <span class="reading" data-bind="cs05.card_recall">100% vs ~93%</span>\n            <h2 class="panel-title">Symbol Recall &amp; Context</h2>\n            <p class="panel-copy" data-bind-html="cs05.card_recall_copy">CodeExplorer matched all 331/331 items; ripgrep guessed or missed 24 Task 4a caller methods from raw grep lines.</p>\n            <code class="panel-code" data-bind="cs05.card_recall_footer">331/331 vs 307/331 verified items</code>\n          </div>\n        </div>\n\n        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs05.participants_html">Tested participants:<br>\n          1. CodeExplorer (ce): v1.78.1 (.NET 10, SQLite + OpenCypher MCP server, 134,067 nodes, 288,527 edges)<br>\n          2. Lexical CLI Baseline: ripgrep (rg v14.1.1) + view_file (pure lexical search + file reading; custom AST scripts disallowed, complementing Case 02)<br>\n          3. LLM Model: Gemini 3.8 Flash (matched subagent prompts without write_to_file; see methodological note below)<br>\n          4. Target Repository: OrchardCMS/OrchardCore (commit 05ad2d9a, 334 projects, 7,837 files)</div>\n      </div>\n    </section>\n\n    <section class="band">\n      <div class="wrap">\n        <div class="band-head">\n          <h2 class="band-title">1. What the agents had to solve on OrchardCore.</h2>\n          <p class="band-lede">\n            In a modular .NET monolith like OrchardCore, architectural rules span 334 projects: verifying security invariants, layer boundaries, reactive event pipelines, and breaking-change blast radius requires joining attributes, inheritance hierarchies, member access, and multi-hop call chains.\n          </p>\n        </div>\n\n        <div class="panels panels--4">\n          <div class="panel">\n            <div class="panel-head">\n              <h3 class="panel-title">AppSec AuthorizeAsync Audit</h3>\n              <span class="badge badge--accent">Task 1</span>\n            </div>\n            <p class="panel-copy">Audit all 88 non-anonymous [HttpPost], [HttpPut], and [HttpDelete] actions across 5 security modules to find which actions call AuthorizeAsync within 1 to 2 hops vs which do not.</p>\n            <code class="panel-code">67 calling vs 21 missing AuthorizeAsync</code>\n          </div>\n          <div class="panel">\n            <div class="panel-head">\n              <h3 class="panel-title">YesSql.ISession Boundary Audit</h3>\n              <span class="badge badge--win">Task 2</span>\n            </div>\n            <p class="panel-copy">Identify every Controller and Display Driver across src/OrchardCore.Modules/* that bypasses domain services to invoke operations directly on an injected YesSql.ISession field.</p>\n            <code class="panel-code">25 classes across 13 modules (ACCESSED_BY)</code>\n          </div>\n          <div class="panel">\n            <div class="panel-head">\n              <h3 class="panel-title">PublishedAsync Event Fan-Out</h3>\n              <span class="badge badge--cool">Task 3</span>\n            </div>\n            <p class="panel-copy">Locate all PublishingAsync and PublishedAsync content handlers across the monorepo and trace their 1 to 2 hop downstream calls into DB/index stores, tag caches, and workflows.</p>\n            <code class="panel-code">16 concrete + 6 base handler methods</code>\n          </div>\n          <div class="panel">\n            <div class="panel-head">\n              <h3 class="panel-title">IContentManager Blast Radius</h3>\n              <span class="badge badge--accent">Task 4</span>\n            </div>\n            <p class="panel-copy">Find all projects calling GetAsync, CreateAsync, or PublishAsync (including via DI service locators) and isolate over-coupled DEPENDS_ON projects with 0 calls.</p>\n            <code class="panel-code">19 caller projects + 38 over-coupled projects</code>\n          </div>\n        </div>\n      </div>\n    </section>\n\n    <section class="band band--deep">\n      <div class="wrap">\n        <div class="band-head">\n          <h2 class="band-title">2. Execution telemetry scorecard.</h2>\n          <p class="band-lede">\n            Measured from paired A/B agent runs on the same OrchardCMS/OrchardCore commit with matched subagent system prompts.\n          </p>\n        </div>\n\n        <div class="table-surface">\n          <div class="table-caption-bar">\n            <span>Paired A/B Agent Telemetry on OrchardCMS/OrchardCore (334 Projects, 7,837 Files)</span>\n            <span class="measured">Source: benchmarks/05-polyglot-architecture-and-blast-radius/results/metrics.json</span>\n          </div>\n          <table class="bench-table">\n            <thead>\n              <tr>\n                <th>Metric</th>\n                <th>ripgrep + File Reads</th>\n                <th>CodeExplorer</th>\n                <th>Delta</th>\n              </tr>\n            </thead>\n            <tbody>\n              <tr>\n                <td>Time to Answer (<code>send_message</code>)</td>\n                <td class="cell-loss" data-bind="cs05.tbl_time_rg">664 s (11 min 04 sec) / 701 s wall</td>\n                <td class="cell-win" data-bind="cs05.tbl_time_ce">265 s (4 min 25 sec) / 299 s wall</td>\n                <td class="cell-win" data-bind="cs05.tbl_time_delta">2.51× faster (2.34× wall)</td>\n              </tr>\n              <tr>\n                <td>LLM Turns, Steps &amp; Compactions</td>\n                <td class="cell-loss" data-bind="cs05.tbl_turns_rg">193 turns / 389 steps (0 compactions)</td>\n                <td class="cell-win" data-bind="cs05.tbl_turns_ce">92 turns / 184 steps (0 compactions)</td>\n                <td class="cell-win" data-bind="cs05.tbl_turns_delta">2.10× fewer turns (2.11× fewer steps)</td>\n              </tr>\n              <tr>\n                <td>Total Tool Calls &amp; File Reads</td>\n                <td class="cell-loss" data-bind-html="cs05.tbl_calls_rg">192 (74 <code>rg</code> + 117 <code>view_file</code>, 1 <code>send_message</code>)</td>\n                <td class="cell-win" data-bind-html="cs05.tbl_calls_ce">91 (54 <code>mcp</code> + 36 <code>view_file</code>, 1 <code>send_message</code>)</td>\n                <td class="cell-win" data-bind="cs05.tbl_calls_delta">2.11× fewer calls (3.25× fewer reads)</td>\n              </tr>\n              <tr>\n                <td>Raw Tool Output Ingested</td>\n                <td class="cell-loss" data-bind="cs05.tbl_payload_rg">573,355 chars (~143,339 tokens)</td>\n                <td class="cell-win" data-bind="cs05.tbl_payload_ce">294,355 chars (~73,589 tokens)</td>\n                <td class="cell-win" data-bind="cs05.tbl_payload_delta">1.95× less tool payload</td>\n              </tr>\n              <tr>\n                <td>Cumulative Input Tokens</td>\n                <td class="cell-loss" data-bind="cs05.tbl_in_rg">16,098,025 est. (25,878,074 API tokens)</td>\n                <td class="cell-win" data-bind="cs05.tbl_in_ce">3,910,897 est. (6,000,146 API tokens)</td>\n                <td class="cell-win" data-bind="cs05.tbl_in_delta">4.12× fewer input tokens (4.31× API tokens)</td>\n              </tr>\n              <tr>\n                <td>API Cost w/ 90% Cache Discount (Gemini Flash)</td>\n                <td class="cell-num" data-bind="cs05.tbl_cost_rg">$1.91 Flash ($7.51 Pro)</td>\n                <td class="cell-win" data-bind="cs05.tbl_cost_ce">$0.65 Flash ($2.52 Pro)</td>\n                <td class="cell-win" data-bind="cs05.tbl_cost_delta">2.94× cheaper</td>\n              </tr>\n              <tr>\n                <td>Symbol Recall &amp; Context Health (Tasks 1 to 4)</td>\n                <td class="cell-num" data-bind="cs05.tbl_recall_rg">92.7% (307 / 331; 24 Task 4a caller errors)</td>\n                <td class="cell-win" data-bind="cs05.tbl_recall_ce">100% (331 / 331 verified items)</td>\n                <td data-bind-html="cs05.tbl_recall_delta"><strong>+24 caller edges resolved via AST</strong></td>\n              </tr>\n            </tbody>\n          </table>\n        </div>\n\n        <div class="tradeoff-note" style="margin-top: var(--space-lg);">\n          <strong>Methodological &amp; impartiality notes:</strong><br>\n          1. <strong>Controlled baseline scope (pure <code>rg</code> + <code>view_file</code>):</strong> Unlike Case Studies 01 and 02 (where baseline agents had <code>write_to_file</code> access and wrote custom TypeScript/Python AST parsers), neither subagent here had <code>write_to_file</code>, and <code>baseline-agent.md</code> explicitly forbade writing custom AST/graph-walking scripts. This isolates the interactive <code>rg</code> + <code>view_file</code> workflow most coding agents run out of the box.<br>\n          2. <strong>Why <code>CodeExplorer</code> finished in <code>92</code> turns (<code>184</code> steps) vs <code>ripgrep</code>\'s <code>193</code> turns (<code>389</code> steps):</strong> The <code>CodeExplorer</code> MCP agent executed <code>54</code> MCP calls (<code>51</code> <code>execute_custom_read_cypher</code> queries, <code>2</code> <code>get_taxonomy</code> calls, and <code>1</code> <code>get_workspace_status</code> call) plus <code>36</code> targeted <code>view_file</code> calls (<code>31</code> C# source files, <code>1</code> MCP schema, and <code>4</code> spilled outputs). By contrast, <code>ripgrep</code> ran <code>74</code> <code>rg</code> searches and <code>117</code> C# <code>view_file</code> reads, burning <code>4.12×</code> more cumulative input tokens (<code>16.10M</code> vs <code>3.91M</code>).<br>\n          3. <strong>Source-verified output audit (<code>331</code> ground-truth items):</strong> <code>CodeExplorer</code> matched <code>331 / 331</code> items (<code>100%</code>). <code>ripgrep</code> matched <code>307 / 331</code> (<code>92.7%</code>): while it reached <code>100%</code> on Tasks 1, 2, 3, and 4b, on Task 4a (<code>94 / 118</code>) raw <code>rg</code> call-site lines lacked enclosing method headers, leading the agent to guess non-existent method names (<code>AddCreateContentEndpoint</code> instead of <code>HandleAsync</code> on <code>CreateEndpoint</code>, <code>ExecuteAsync</code> instead of <code>SaveAsync</code> on <code>SaveContentItemsStep</code>, <code>BuildMenuShapeAsync</code> instead of <code>DiscoverAsync</code> on <code>MenuShapes</code>, and <code>MetaWeblogGetUserBlogsAsync</code> in place of 5 distinct <code>MetaWeblog*</code> methods on <code>MetaWeblogHandler</code>).\n        </div>\n      </div>\n    </section>\n\n    <section class="band" style="border-bottom: none;">\n      <div class="wrap">\n        <div id="prompts" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">\n          <div class="prompt-stack-head">\n            <h2 class="prompt-stack-title">3. Reproducibility: matched prompts &amp; task specification.</h2>\n            <span class="prompt-stack-note">Click any drawer below to expand verbatim prompt text</span>\n          </div>\n          <details class="prompt-drawer">\n            <summary>\n              <span class="prompt-drawer-title">\n                <span class="badge badge--accent">Task Prompt</span>\n                <span>prompts/task-prompt.md: Shared 4-Part OrchardCore Audit Task Given Identically to Both Agents</span>\n              </span>\n              <span class="prompt-drawer-toggle"></span>\n            </summary>\n            <div class="prompt-drawer-body">\n              <pre class="code-block" data-bind-file="benchmarks/05-polyglot-architecture-and-blast-radius/prompts/task-prompt.md">Perform a comprehensive, 4-part architectural governance, security, and blast-radius audit on the `OrchardCMS/OrchardCore` modular .NET monolith located at `./repos/OrchardCore` (`src/OrchardCore/OrchardCore.*` and `src/OrchardCore.Modules/OrchardCore.*`, excluding `test/` projects, `src/Templates/`, and `*Tests*` files). Answer all four engineering questions below with 100% completeness (do not guess, sample, or truncate items). To keep both query outputs and your final report concise, **do not include file path columns** and **use compact grouped bullet lists** rather than wide multi-line Markdown tables:\n\n1. **Task 1 — AppSec Authorization Audit: State-Mutating Controller Actions Missing `AuthorizeAsync` (`Negative Graph Query / NOT EXISTS`)**:\n   Across the following 5 security-sensitive modules:\n   - `OrchardCore.Users`\n   - `OrchardCore.Roles`\n   - `OrchardCore.Tenants`\n   - `OrchardCore.ContentTypes`\n   - `OrchardCore.Workflows`\n   Identify every public action method (`ControllerClass.ActionMethod`) on an MVC/API controller class (inheriting from `Controller` or `ControllerBase`, or decorated with `[Controller]` / `[ApiController]`) that is decorated with `[HttpPost]`, `[HttpPut]`, or `[HttpDelete]` (excluding `[AllowAnonymous]` actions) and:\n   - **(1a)** Calls `IAuthorizationService.AuthorizeAsync` directly (`1` hop) or via a helper method within `2` hops (`1..2` hops), vs\n   - **(1b)** **Does NOT call `AuthorizeAsync` within `1..2` hops** (indicating whether class-level attributes like `[Admin]` or `[Authorize]` are present on the controller).\n   Group by module and report the exact counts and compact list of `ControllerClass.ActionMethod` for both **(1a)** and **(1b)**.\n\n2. **Task 2 — Architectural Boundary Violations: Web &amp; UI Layer Bypassing Services to Access `YesSql.ISession` Directly (`Semantic Invariant Audit`)**:\n   In a clean modular architecture, MVC controllers and UI display drivers should interact with domain services (`IContentManager`, `ISiteService`, stores) rather than querying or mutating the low-level `YesSql.ISession` document session directly.\n   Across all modules under `src/OrchardCore.Modules/*`, identify every non-test **Controller** class (inheriting from `Controller` or `ControllerBase`, or decorated with `[Controller]` / `[ApiController]`) and **Display Driver** class (inheriting from or implementing any `*DisplayDriver*` contract such as `DisplayDriver`, `ContentPartDisplayDriver`, `ContentFieldDisplayDriver`, `SectionDisplayDriver`, or `IDisplayDriver`) whose methods **directly invoke methods on an injected `YesSql.ISession` member** (such as `Query`, `QueryIndex`, `SaveAsync`, `GetAsync`, `CancelAsync`, `CreateConnectionAsync`).\n   Group by module (`.csproj` project name), report the exact count of violating classes and method-to-session operation pairs per module, and list `ClassName.MethodName -&gt; ISession.Operation`.\n\n3. **Task 3 — Event Lifecycle Side-Effect Fan-Out: What Happens Across Modules When Content Is Published? (`Cross-Module Reactive Pipeline`)**:\n   When content is published in `OrchardCore`, the pipeline broadcasts `PublishingAsync` and `PublishedAsync` across content handlers (`IContentHandler`, `ContentHandlerBase`, `ContentPartHandler`, `ContentFieldHandler`, or `IScopedIndexProvider` implementations).\n   Identify every non-test class across `src/OrchardCore/` and `src/OrchardCore.Modules/` that implements or overrides `PublishingAsync` or `PublishedAsync`, and trace its **downstream calls (`1 to 2` hops)** to classify what side-effects each handler triggers:\n   - **Database / Session / Index / Content / Store mutation** (`ISession`, `*Entries`, `*IndexProvider`, `*TaskManager`, `*Store`, `IContentManager`, `IContentDefinitionManager`, `ISiteService`, `IAuditTrailManager`, `ISitemapUpdateHandler`)\n   - **Cache invalidation** (`ITagCache`, `RemoveTagAsync`, `IMemoryCache`, `IDistributedCache`)\n   - **Workflow / Deferred Task / Template trigger** (`IWorkflowManager`, `TriggerEventAsync`, `AddDeferredTask`, `ILiquidTemplateManager`)\n   Report the total count of handler methods (`ClassName.PublishingAsync` / `ClassName.PublishedAsync`) and list `Module -&gt; HandlerClass.MethodName -&gt; [Triggered Downstream Services/Methods]`.\n\n4. **Task 4 — Breaking-Change Blast Radius &amp; Unused Project Dependencies (`Layer 1–3 Cross-Layer Coupling`)**:\n   Suppose we introduce a breaking signature change to these 3 core contract methods on `IContentManager` in `OrchardCore.ContentManagement.Abstractions`:\n   - `IContentManager.GetAsync`\n   - `IContentManager.CreateAsync`\n   - `IContentManager.PublishAsync`\n   Determine across all non-test projects (`!is_test`, excluding `test/` and `src/Templates/`):\n   - **(4a) Direct Call Blast Radius**: Which projects contain classes/methods that invoke at least one of these 3 `IContentManager` methods directly (`1` hop), and how many distinct caller methods (`CallerClass.CallerMethod`) invoke each of `GetAsync`, `CreateAsync`, and `PublishAsync` per project?\n   - **(4b) Over-Coupled Projects (`DEPENDS_ON` Without Call Usage)**: Which non-test projects declare a direct project dependency (`ProjectReference` / `DEPENDS_ON`) on `OrchardCore.ContentManagement.Abstractions`, yet contain **zero calls (`0` call sites)** to any of `GetAsync`, `CreateAsync`, or `PublishAsync`?\n   Report exact project counts and compact lists for both **(4a)** and **(4b)**.</pre>\n            </div>\n          </details>\n\n          <details class="prompt-drawer">\n            <summary>\n              <span class="prompt-drawer-title">\n                <span class="badge badge--win">System Prompt (ce)</span>\n                <span>prompts/graph-agent.md: Symmetric System Instructions for CodeExplorer Agent</span>\n              </span>\n              <span class="prompt-drawer-toggle"></span>\n            </summary>\n            <div class="prompt-drawer-body">\n              <pre class="code-block" data-bind-file="benchmarks/05-polyglot-architecture-and-blast-radius/prompts/graph-agent.md"># Agent System Instructions\n\nYou are a senior software engineer analyzing the `OrchardCMS/OrchardCore` repository (`334` projects, `7,837` files).\nAnswer all architectural questions with 100% accuracy and completeness based on the repository.\n\nCRITICAL BENCHMARK RULES:\n1. Use the **CodeExplorer MCP server (`codeexplorer`)** (passing `workspacePath: "./repos/OrchardCore"` to query the pre-indexed `.codeexplorer/graph.db` semantic graph) and `read_file` to inspect source files when needed. Do not invoke `ce` or `ce.exe` via `run_command`; call the `codeexplorer` MCP tools directly.\n2. To inspect the graph schema (node labels, properties, and relationship types) and query the graph, use the `codeexplorer` MCP tools (`get_taxonomy`, `execute_custom_read_cypher`, `find_symbol`, `get_call_chain`, `get_project_dependencies`, etc.).\n3. You are STRICTLY FORBIDDEN from reading or referencing anything inside `benchmarks/`.\n4. Do NOT modify or create any files inside the repository.</pre>\n            </div>\n          </details>\n\n          <details class="prompt-drawer">\n            <summary>\n              <span class="prompt-drawer-title">\n                <span class="badge badge--cool">System Prompt (ripgrep)</span>\n                <span>prompts/baseline-agent.md: Symmetric System Instructions for ripgrep Baseline Agent</span>\n              </span>\n              <span class="prompt-drawer-toggle"></span>\n            </summary>\n            <div class="prompt-drawer-body">\n              <pre class="code-block" data-bind-file="benchmarks/05-polyglot-architecture-and-blast-radius/prompts/baseline-agent.md"># Agent System Instructions\n\nYou are a senior software engineer analyzing the `OrchardCMS/OrchardCore` repository (`334` projects, `7,837` files).\nAnswer all architectural questions with 100% accuracy and completeness based on the repository.\n\nCRITICAL BENCHMARK RULES:\n1. You have access to the `ripgrep` CLI (`rg`) via `run_command` and `read_file` to inspect source files when needed. Do not write custom AST/graph-walking scripts; use `rg` searches and `read_file`.\n2. You are STRICTLY FORBIDDEN from running `ce`, `ce.exe`, `codeexplorer`, or accessing `.codeexplorer/graph.db` (always pass `-g "!.codeexplorer/**"` if needed).\n3. You are STRICTLY FORBIDDEN from reading or referencing anything inside `benchmarks/`.\n4. Do NOT modify or create any files inside the repository.</pre>\n            </div>\n          </details>\n        </div>\n      </div>\n    </section>'},"/benchmarks/06-precommit-architectural-guard":{routePath:"/benchmarks/06-precommit-architectural-guard",pageKind:"benchmark-case",title:"Case Study 06: Pre-Commit Architectural Guard (CodeExplorer)",description:"Pre-Commit Architectural Guard walkthrough on argoproj/argo-cd (7 projects, 4,803 files): CodeExplorer evaluates 6 production invariant rules in 55 ms with zero LLM tokens ($0.00) and non-zero CI exit codes on violations.",canonical:"https://code-explorer.app/benchmarks/06-precommit-architectural-guard",ogUrl:"https://code-explorer.app/benchmarks/06-precommit-architectural-guard",ogTitle:"Case Study 06: Pre-Commit Architectural Guard (CodeExplorer)",ogDescription:"Pre-Commit Architectural Guard walkthrough on argoproj/argo-cd (7 projects, 4,803 files): CodeExplorer evaluates 6 production invariant rules in 55 ms with zero LLM tokens ($0.00) and non-zero CI exit codes on violations.",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 06: Pre-Commit Architectural Guard</span>
          </div>
          <span class="measured" data-bind="cs06.crumb_scale">7 projects, 4,803 files</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 06: Automated Pre-Commit Architectural Guard.</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Pre-commit architectural guard walkthrough on argoproj/argo-cd (Kubernetes continuous delivery platform with 7 manifest projects and 4,803 files). Demonstrates how CodeExplorer Semantic Invariant Gates (SIG) evaluate 6 production rules in 55 ms with zero LLM tokens ($0.00), freeze legacy technical debt into line-shift-immune SHA-256 baselines, block single-line PR regressions, and monotonically tighten architectural ceilings.
            </p>
            <div class="hero-controls">
              <a href="#scorecard" class="btn btn--primary">View Invariant Scorecard</a>
              <a href="#ratchet-lifecycle" class="btn">4-Phase Ratchet Lifecycle</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs06.card_speedup">55 ms</span>
            <h2 class="panel-title">Pre-Commit Latency</h2>
            <p class="panel-copy" data-bind-html="cs06.card_speed_copy">Evaluates all 6 production architectural gates across 4,803 files in 55 ms parallel wall-clock (163 ms summed across threads).</p>
            <code class="panel-code" data-bind="cs06.card_turns_footer">27 ms average query time per gate</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs06.card_tokens">0</span>
            <h2 class="panel-title">Tokens Consumed</h2>
            <p class="panel-copy" data-bind-html="cs06.card_tokens_copy">0 tokens ($0.00 cost). Runs entirely offline as a compiled native binary with zero network calls.</p>
            <code class="panel-code" data-bind="cs06.card_cost_footer">Zero API cost / local pre-commit execution</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool" data-bind="cs06.card_cli">Exit 1 / 0</span>
            <h2 class="panel-title">Native CI/CD Blocker</h2>
            <p class="panel-copy" data-bind-html="cs06.card_cli_copy">Blocks Day 0 debt (Exit 1), freezes SHA-256 baselines (Exit 0), and rejects any single new PR leak.</p>
            <code class="panel-code" data-bind="cs06.card_cli_footer">Line-shift immune SHA-256 ratchet</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading" data-bind="cs06.card_recall">6 of 6</span>
            <h2 class="panel-title">Architectural Invariants</h2>
            <p class="panel-copy" data-bind-html="cs06.card_recall_copy">Evaluated all 6 rules: 2 PASS, 1 WARN, 3 FAIL with exact call sites, line numbers, and AST symbols.</p>
            <code class="panel-code" data-bind="cs06.card_recall_footer">3 layer leaks &amp; 12 god types caught</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs06.participants_html">Evaluated system &amp; configuration:<br>
          1. CodeExplorer (ce): v2.2.1 (Native Rust, SQLite + Cypher, Semantic Invariant Gates &amp; SHA-256 Baseline Ratchet, 97,879 nodes, 269,852 edges)<br>
          2. Evaluation Mode: 4-Phase CLI Lifecycle (ce gate check + ce gate ratchet --update + ce gate details): 0 tokens, $0.00<br>
          3. Target Repository: argoproj/argo-cd (commit 58eefc9, 7 projects, 4,803 files)</div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. The 6 pre-commit architectural invariant rules.</h2>
          <p class="band-lede">
            To prevent architecture drift, teams enforce rules at pre-commit and PR review time. CodeExplorer evaluates these invariants deterministically as zero-match Cypher gates.
          </p>
        </div>

        <div class="panels panels--3">
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Reverse Layer Inversion Shield</h3>
              <code class="badge badge--win">SIG-P-B-101</code>
            </div>
            <p class="panel-copy">Foundational utility packages (util/**) must remain self-contained and never directly call package functions in server/**, controller/**, reposerver/**, or cmpserver/**.</p>
            <code class="panel-code">FAIL: 3 direct cross-layer call sites</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">God Type Complexity Limit</h3>
              <code class="badge badge--accent">SIG-C-R-102</code>
            </div>
            <p class="panel-copy">No production Go struct or TypeScript class may declare more than 30 methods in a single type unit without an explicit ratchet exemption.</p>
            <code class="panel-code">FAIL: 12 types (11 Go + 1 TS)</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">GitOps Engine Isolation</h3>
              <code class="badge badge--cool">SIG-P-B-103</code>
            </div>
            <p class="panel-copy">The embedded gitops-engine/** subsystem must remain strictly standalone with zero upward package calls into Argo CD host services or util/**.</p>
            <code class="panel-code">PASS: 0 upward host calls</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Storage Abstraction Boundary</h3>
              <code class="badge badge--cool">SIG-P-B-104</code>
            </div>
            <p class="panel-copy">Raw Kubernetes secret repository storage backends (repository_secrets.go) must be encapsulated strictly within util/db.</p>
            <code class="panel-code">PASS: 0 external call sites</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Notification DB Decoupling</h3>
              <code class="badge badge--win">SIG-P-B-105</code>
            </div>
            <p class="panel-copy">Notification utilities in util/notification must not instantiate standalone database instances or call db.NewDB directly.</p>
            <code class="panel-code">FAIL: 2 violation sites in service.go</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Public Auth Bypass Audit</h3>
              <code class="badge badge--accent">SIG-M-B-106</code>
            </div>
            <p class="panel-copy">All server endpoints implementing AuthFuncOverride bypass standard authentication and must be explicitly audited and allowlisted.</p>
            <code class="panel-code">WARN: 4 legitimate overrides audited</code>
          </div>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div id="scorecard" class="band-head">
          <h2 class="band-title">2. Semantic invariant gates evaluation scorecard.</h2>
          <p class="band-lede">
            Evaluated natively on argoproj/argo-cd @ 58eefc9 via ce gate check in 55 ms parallel wall-clock time (163 ms summed across worker threads) across 97,879 graph nodes and 269,852 relationships (5.25 s cold scan, 59.9 MB DB).
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Automated Gate Evaluation on argoproj/argo-cd (7 Manifest Projects, 4,803 Files)</span>
            <span class="measured">Source: benchmarks/06-precommit-architectural-guard/results/metrics.json</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Gate ID &amp; Invariant Rule</th>
                <th>Scope &amp; Dimension</th>
                <th>Target Subsystems</th>
                <th>Query Time</th>
                <th>Findings Detected</th>
                <th>Status &amp; Action</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><code>SIG-P-B-101</code><br><strong>Reverse Layer Inversion Shield</strong></td>
                <td>Module &times; Boundaries</td>
                <td><code>util/**</code> &rarr; <code>server/**</code>, <code>controller/**</code>, <code>reposerver/**</code>, <code>cmpserver/**</code></td>
                <td class="cell-num">36 ms</td>
                <td class="cell-loss">3 call sites</td>
                <td class="cell-loss"><code class="badge badge--loss">FAIL</code> (Block PR)</td>
              </tr>
              <tr>
                <td><code>SIG-C-R-102</code><br><strong>God Type Complexity Limit</strong></td>
                <td>Class &times; Resources</td>
                <td>Production Go structs &amp; TS classes (&gt;30 methods)</td>
                <td class="cell-num">18 ms</td>
                <td class="cell-loss">12 types (11 Go + 1 TS)</td>
                <td class="cell-loss"><code class="badge badge--loss">FAIL</code> (Block PR)</td>
              </tr>
              <tr>
                <td><code>SIG-P-B-103</code><br><strong>GitOps Engine Layer Isolation</strong></td>
                <td>Module &times; Boundaries</td>
                <td><code>gitops-engine/**</code> &rarr; Argo CD host packages</td>
                <td class="cell-num">29 ms</td>
                <td class="cell-win">0 upward calls</td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (Isolated)</td>
              </tr>
              <tr>
                <td><code>SIG-P-B-104</code><br><strong>Storage Abstraction Boundary</strong></td>
                <td>Module &times; Boundaries</td>
                <td><code>repository_secrets.go</code> access outside <code>util/db</code></td>
                <td class="cell-num">50 ms</td>
                <td class="cell-win">0 external calls</td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (Encapsulated)</td>
              </tr>
              <tr>
                <td><code>SIG-P-B-105</code><br><strong>Notification Subsystem Decoupling</strong></td>
                <td>Module &times; Boundaries</td>
                <td><code>util/notification</code> direct <code>db.NewDB</code> calls</td>
                <td class="cell-num">29 ms</td>
                <td class="cell-loss">2 call sites</td>
                <td class="cell-loss"><code class="badge badge--loss">FAIL</code> (Block PR)</td>
              </tr>
              <tr>
                <td><code>SIG-M-B-106</code><br><strong>Public Authentication Bypass Audit</strong></td>
                <td>Method &times; Boundaries</td>
                <td><code>server/**</code> <code>AuthFuncOverride</code> endpoints</td>
                <td class="cell-num">1 ms</td>
                <td class="cell-num">4 endpoints</td>
                <td class="cell-num"><code class="badge badge--accent">WARN</code> (Audited)</td>
              </tr>
              <tr style="border-top: 1px solid var(--border-subtle);">
                <td><strong>Total Suite (parallel SQLite &amp; YAML)</strong></td>
                <td>Agnostic</td>
                <td>4,803 files across 7 manifest projects</td>
                <td class="cell-win"><strong>55 ms</strong> (163 ms summed)</td>
                <td>17 errors + 4 warnings</td>
                <td class="cell-loss"><strong>Exit 1 (Build Blocked)</strong></td>
              </tr>
            </tbody>
          </table>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);">
          <strong>Key architectural takeaways: Deterministic pre-commit gate execution</strong><br>
          1. <strong>Compiled native Rust binary execution:</strong> <code>ce gate check</code> evaluates declarative Cypher structural invariant rules in parallel against the local SQLite graph database. All 6 gates complete in <strong>55 milliseconds</strong> wall-clock time (<strong>163 ms</strong> summed across worker threads) with <strong>0 tokens</strong> and <strong>$0.00 cost</strong>.<br>
          2. <strong>Zero false positives on Dependency Inversion:</strong> By targeting direct exported package-level calls (<code>NOT (:Type)-[:HAS_METHOD]-&gt;(callee)</code>), <code>SIG-P-B-101</code> isolates the exact 3 true upward dependencies in <code>util/session</code>, <code>util/app/discovery</code>, and <code>util/webhook</code> while cleanly passing <code>util/git</code> and <code>util/helm</code> (which properly invert dependencies via local cache interfaces).<br>
          3. <strong>Continuous CI/CD enforcement:</strong> Returns an immutable binary exit code (<code>0</code> for pass, <code>1</code> for fail) suitable for git pre-commit hooks and GitHub Actions without introducing non-deterministic LLM loops into the pull-request path.
        </div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div id="ratchet-lifecycle" class="band-head">
          <h2 class="band-title">3. Brownfield adoption: 4-phase SHA-256 ratchet lifecycle.</h2>
          <p class="band-lede">
            Mature codebases cannot halt feature delivery for weeks to refactor 70-method structs on Day 1. CodeExplorer hashes structural AST tuples instead of volatile line numbers so teams can turn gates on in CI without fixing old violations first.
          </p>
        </div>

        <div class="panels panels--4">
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Day 0 Debt Discovery</h3>
              <span class="badge badge--accent">Phase 1</span>
            </div>
            <p class="panel-copy">Run ce gate check on unbaselined argo-cd: surfaces all 17 existing errors and 4 auth overrides in 55 ms.</p>
            <code class="panel-code">Exit 1: 21 new findings</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Line-Shift-Immune Freeze</h3>
              <span class="badge badge--win">Phase 2</span>
            </div>
            <p class="panel-copy">Run ce gate ratchet --update to snapshot SHA-256 AST hashes. Inserting +15 header lines in service.go triggers zero false alarms.</p>
            <code class="panel-code">Exit 0: 0 new, 21 tolerated (50 ms)</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Surgical PR Blocker</h3>
              <span class="badge badge--cool">Phase 3</span>
            </div>
            <p class="panel-copy">A PR adds GetClusterSecretCount calling db.NewDB. All 21 legacy items stay quiet; ce gate details isolates only the 1 new leak.</p>
            <code class="panel-code">Exit 1: 1 new at service.go:188</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Monotonic Debt Ratchet</h3>
              <span class="badge badge--win">Phase 4</span>
            </div>
            <p class="panel-copy">Refactoring GetCommitMetadata drops SIG-P-B-105 from 2 to 1. ce detects the improvement and locks the lower ceiling permanently.</p>
            <code class="panel-code">Exit 0: ceiling locked 2 to 1 (55 ms)</code>
          </div>
        </div>

        <div class="table-surface" style="margin-top: var(--space-xl);">
          <div class="table-caption-bar">
            <span>Measured 4-Phase Ratchet Progression on argoproj/argo-cd (util/notification/argocd/service.go)</span>
            <span class="measured">Source: results/ratchet-lifecycle-output.txt</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Lifecycle Phase</th>
                <th>Engineering Action</th>
                <th>CLI Command</th>
                <th>Check Time</th>
                <th>Gate State</th>
                <th>CI Exit</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong>Phase 1: Day 0 Audit</strong></td>
                <td>Initial check on unbaselined repository</td>
                <td><code>ce gate check</code></td>
                <td class="cell-num">55 ms</td>
                <td class="cell-loss">17 errors + 4 warnings (<code>21 new</code>)</td>
                <td class="cell-loss"><code class="badge badge--loss">Exit 1</code></td>
              </tr>
              <tr>
                <td><strong>Phase 2: Baseline + Shift</strong></td>
                <td>Snapshot SHA-256 baselines, then insert <code>+15</code> comment lines above violations in <code>service.go</code></td>
                <td><code>ce gate ratchet --update</code><br><code>ce gate check --scan</code></td>
                <td class="cell-num">50 ms<br><span class="tone-muted">470 ms w/ scan</span></td>
                <td class="cell-win"><code>0 new</code>, <code>21 tolerated</code> (graph preserved)</td>
                <td class="cell-win"><code class="badge badge--win">Exit 0</code></td>
              </tr>
              <tr>
                <td><strong>Phase 3: PR Regression</strong></td>
                <td>Add <code>GetClusterSecretCount</code> calling <code>db.NewDB</code> in <code>service.go:188</code></td>
                <td><code>ce gate check</code><br><code>ce gate details</code></td>
                <td class="cell-num">52 ms<br><span class="tone-muted">27 ms details</span></td>
                <td class="cell-loss"><code>1 new</code> on <code>SIG-P-B-105</code>, <code>21 tolerated</code></td>
                <td class="cell-loss"><code class="badge badge--loss">Exit 1</code></td>
              </tr>
              <tr>
                <td><strong>Phase 4: Debt Paydown</strong></td>
                <td>Refactor <code>GetCommitMetadata</code> to injected <code>ArgoDB</code> (violations drop <code>2</code> &rarr; <code>1</code>)</td>
                <td><code>ce gate check</code><br><code>ce gate ratchet --update</code></td>
                <td class="cell-num">55 ms</td>
                <td class="cell-win"><code>0 new</code>, <code>20 tolerated</code> (ceiling locked <code>2</code> &rarr; <code>1</code>)</td>
                <td class="cell-win"><code class="badge badge--win">Exit 0</code></td>
              </tr>
            </tbody>
          </table>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);">
          <strong>Why SHA-256 AST fingerprinting survives everyday refactoring:</strong><br>
          Each baseline entry in <code>.ce/baselines/*.json</code> hashes <code>SHA256(GateId || FilePath || CallerSymbol || TargetSymbol || OccurrenceIndex)</code> rather than source line numbers. When <code>+15</code> lines were inserted at the top of <code>service.go</code> (shifting <code>GetCommitMetadata</code> from line <code>66</code> to <code>81</code> and <code>GetAppDetails</code> from line <code>89</code> to <code>104</code>), the incremental Rust scanner re-indexed the edited file in <code>401 ms</code> (<code>470 ms</code> total with gate check) and preserved both fingerprints with <code>0</code> false positives.
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">4. Source-verified findings on argoproj/argo-cd.</h2>
          <p class="band-lede">
            Every violation reported across the failing and warning gates was verified directly against the Go and TypeScript source files at commit 58eefc9.
          </p>
        </div>

        <div class="panels panels--2">
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">3 Reverse Layer Leaks &amp; 2 Direct DB Calls</h3>
              <code class="badge badge--loss">SIG-P-B-101 &amp; 105</code>
            </div>
            <p class="panel-copy">
              SIG-P-B-101 (util/** upward calls):<br>
              1. util/session/sessionmanager.go:288: Parse &rarr; GetProjectRoleFromSubject (server/rbacpolicy)<br>
              2. util/app/discovery/discovery.go:171: cmpSupports &rarr; cmpserver/apiclient<br>
              3. util/webhook/webhook.go:500: storePreviouslyCachedManifests &rarr; NewManifestKey (reposerver/cache)<br><br>
              SIG-P-B-105 (util/notification direct DB instantiation):<br>
              1. util/notification/argocd/service.go:66: GetCommitMetadata &rarr; db.NewDB<br>
              2. util/notification/argocd/service.go:89: GetAppDetails &rarr; db.NewDB
            </p>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">12 Polyglot God Types &amp; 4 Public Auth Overrides</h3>
              <code class="badge badge--accent">SIG-C-R-102 &amp; 106</code>
            </div>
            <p class="panel-copy">
              SIG-C-R-102 (&gt;30 methods across Go &amp; TypeScript):<br>
              ApplicationController (83), SettingsManager (75), client (64), db (60), Server (59), nativeGitClient (51), store (45), ArgoCDSettings (38), Angular ApplicationsService (36 in applications-service.ts), Service (35), syncContext (35), and Cache (34).<br><br>
              SIG-M-B-106 (AuthFuncOverride public gRPC endpoints):<br>
              server/session/session.go:103 (login), server/settings/settings.go:202 (UI login config), server/version/version.go:76 (CLI version), and server/server.go:969 (healthServer probes).
            </p>
          </div>
        </div>
      </div>
    </section>

    <section class="band" style="border-bottom: none;">
      <div class="wrap">
        <div id="yaml-suite" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">
          <div class="prompt-stack-head">
            <h2 class="prompt-stack-title">5. Declarative YAML gates and verbatim CLI transcripts.</h2>
            <span class="prompt-stack-note">Click any drawer below to inspect Cypher gate rules, Day 0 output, or the 4-phase ratchet transcript</span>
          </div>
          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--win">Declarative YAML Suite</span>
                <span>gates/architectural-gates.yaml: Complete 6-Gate Cypher Rule Definitions</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/06-precommit-architectural-guard/gates/architectural-gates.yaml"># ==============================================================================
# CodeExplorer Semantic Invariant Gates (SIG)
# Architectural Governance Suite for argoproj/argo-cd
# Configured in: .codeexplorer/gates/architectural/
# ==============================================================================

# --- Gate 1: Reverse Layer Inversion Shield ---
id: SIG-P-B-101
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Reverse Layer Inversion Shield (util/ calling higher services)"
severity: Error
description: "Foundational utility packages (util/) must remain self-contained and must never directly call package-level functions in server/, controller/, reposerver/, or cmpserver/."
remediation: "Invert dependency using interfaces defined in util/, callbacks, or move the caller to the owning service layer."
message: "Reverse layer inversion: util function '{caller.name}' ({caller.path}) prohibited from calling '{callee.name}' ({callee.path})"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller:Function)-[r:CALLS]-&gt;(callee:Function)
  WHERE caller.path STARTS WITH 'util/'
    AND NOT caller.path CONTAINS '_test.go'
    AND (callee.path STARTS WITH 'server/' OR callee.path STARTS WITH 'controller/' OR callee.path STARTS WITH 'reposerver/' OR callee.path STARTS WITH 'cmpserver/')
    AND NOT (:Type)-[:HAS_METHOD]-&gt;(callee)
    AND callee.name &gt;= 'A' AND callee.name &lt;= 'Z'
  RETURN caller, r, callee AS target

---
# --- Gate 2: God Type Complexity Limit ---
id: SIG-C-R-102
category: Architectural
platform: agnostic
scope: Class
dimension: Resources
name: "God Type Complexity Limit (&gt;30 methods)"
severity: Error
description: "Production structs and classes must declare at most 30 methods. Monolithic God Types degrade maintainability and violate the Single Responsibility Principle."
remediation: "Decompose the struct or class into smaller, cohesive domain components or service delegates."
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (t:Type)
  WHERE coalesce(t.kind, 'class') IN ['class', 'struct']
    AND NOT (coalesce(t.path, t.file_path, '') CONTAINS 'Test' OR coalesce(t.path, t.file_path, '') CONTAINS 'test' OR coalesce(t.path, t.file_path, '') CONTAINS 'mock')
  OPTIONAL MATCH (t)-[:HAS_METHOD]-&gt;(m:Function)
  WITH t, count(m) AS method_count
  WHERE method_count &gt; 30
  RETURN 
    coalesce(t.path, t.file_path) AS file,
    coalesce(t.start_line, 1) AS line,
    coalesce(t.start_col, 1) AS column,
    t.name AS symbol,
    'GodType' AS target,
    'God type detected: ' + t.name + ' has ' + toString(method_count) + ' methods (max allowed: 30)' AS message

---
# --- Gate 3: GitOps Engine Layer Isolation ---
id: SIG-P-B-103
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "GitOps Engine Layer Isolation (Zero Host Calls)"
severity: Error
description: "The embedded gitops-engine/ subsystem must remain strictly standalone and never call upward into Argo CD host services or util/ packages."
remediation: "Keep gitops-engine self-contained; pass Argo CD host behavior via interfaces defined inside gitops-engine/pkg."
message: "Engine boundary leak: gitops-engine function '{caller.name}' ({caller.path}) prohibited from calling host symbol '{callee.name}' ({callee.path})"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller:Function)-[r:CALLS]-&gt;(callee:Function)
  WHERE caller.path STARTS WITH 'gitops-engine/'
    AND NOT caller.path CONTAINS '_test.go'
    AND (callee.path STARTS WITH 'server/' OR callee.path STARTS WITH 'controller/' OR callee.path STARTS WITH 'reposerver/' OR callee.path STARTS WITH 'cmpserver/' OR callee.path STARTS WITH 'applicationset/' OR callee.path STARTS WITH 'util/')
    AND NOT (:Type)-[:HAS_METHOD]-&gt;(callee)
    AND callee.name &gt;= 'A' AND callee.name &lt;= 'Z'
  RETURN caller, r, callee AS target

---
# --- Gate 4: Storage Abstraction Boundary ---
id: SIG-P-B-104
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Storage Abstraction Boundary (Raw Secrets Access Shield)"
severity: Error
description: "Raw Kubernetes secret storage backends (repository_secrets.go) must be encapsulated strictly within util/db and never called directly from other packages."
remediation: "Access repository storage exclusively via the high-level ArgoDB interface."
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller:Function)-[r:CALLS]-&gt;(callee:Function)
  WHERE callee.path CONTAINS 'repository_secrets.go'
    AND NOT caller.path CONTAINS 'util/db'
  RETURN caller, r, callee AS target

---
# --- Gate 5: Notification Subsystem DB Decoupling ---
id: SIG-P-B-105
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Notification Subsystem DB Decoupling"
severity: Error
description: "Notification utilities in util/notification must not construct standalone database instances or call db.NewDB directly; DB instances must be injected."
remediation: "Inject ArgoDB as a dependency rather than creating a new DB instance inside the notification service."
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller:Function)-[r:CALLS]-&gt;(callee:Function)
  WHERE caller.path CONTAINS 'util/notification'
    AND callee.name IN ['NewDB', 'NewSecretDB']
  RETURN caller, r, callee AS target

---
# --- Gate 6: Public Authentication Bypass Audit ---
id: SIG-M-B-106
category: Architectural
platform: agnostic
scope: Method
dimension: Boundaries
name: "Public Authentication Bypass Audit (AuthFuncOverride)"
severity: Warning
description: "All server endpoints implementing AuthFuncOverride bypass standard JWT authentication and must be explicitly audited and documented as intentionally public."
remediation: "Verify that each AuthFuncOverride implementation is intended to be public, or enforce standard JWT authentication."
thresholds:
  warning: 1
  error: 10
query: |
  MATCH (fn:Function)
  WHERE fn.name = 'AuthFuncOverride' AND fn.path CONTAINS 'server/'
  RETURN 
    fn.path AS file,
    coalesce(fn.start_line, 1) AS line,
    coalesce(fn.start_col, 1) AS column,
    fn.name AS symbol,
    'AuthBypass' AS target,
    'Public authentication override detected at ' + fn.path + ':' + toString(coalesce(fn.start_line, 1)) AS message</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--cool">CLI Execution</span>
                <span>results/ce-gate-output.txt: Verbatim ce gate check &amp; ce gate details output on argo-cd</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/06-precommit-architectural-guard/results/ce-gate-output.txt">$ ce gate check -d ./repos/argo-cd

--- Semantic Invariant Gates Evaluation ---

STATUS  ID           CATEGORY       PLATFORM  SCOPE   VIOLATIONS  NAME
--------------------------------------------------------------------------------------------------------------------------------
[FAIL]  SIG-C-R-102  Architectural  agnostic  Class   12 new      God Type Complexity Limit (&gt;30 methods)
[WARN]  SIG-M-B-106  Architectural  agnostic  Method  4 new       Public Authentication Bypass Audit (AuthFuncOverride)
[FAIL]  SIG-P-B-101  Architectural  agnostic  Module  3 new       Reverse Layer Inversion Shield (util/ calling higher services)
[PASS]  SIG-P-B-103  Architectural  agnostic  Module  0           GitOps Engine Layer Isolation (Zero Host Calls)
[PASS]  SIG-P-B-104  Architectural  agnostic  Module  0           Storage Abstraction Boundary (Raw Secrets Access Shield)
[FAIL]  SIG-P-B-105  Architectural  agnostic  Module  2 new       Notification Subsystem DB Decoupling
--------------------------------------------------------------------------------------------------------------------------------
Total: 6 gates | Passed: 2 | Warnings: 1 | Failed: 3 | Duration: 52ms

Tip: Run 'ce gate details' to view failure details and remediation.
Exit code: 1

$ ce gate details -d ./repos/argo-cd

--- Semantic Invariant Gate Details ---

[FAIL] SIG-C-R-102 [Architectural/agnostic] - God Type Complexity Limit (&gt;30 methods) (16ms)
  Rule: Production structs and classes must declare at most 30 methods. Monolithic God Types degrade maintainability and violate the Single Responsibility Principle.
  Remediation: Decompose the struct or class into smaller, cohesive domain components or service delegates.
  Violations (12 new, 0 tolerated, baseline: 0)
  - gitops-engine/pkg/cache/cluster.go:243:6 (store -&gt; GodType): God type detected: store has 45 methods (max allowed: 30)
  - gitops-engine/pkg/sync/sync_context.go:388:6 (syncContext -&gt; GodType): God type detected: syncContext has 35 methods (max allowed: 30)
  - controller/appcontroller.go:120:6 (ApplicationController -&gt; GodType): God type detected: ApplicationController has 83 methods (max allowed: 30)
  - pkg/apiclient/apiclient.go:164:6 (client -&gt; GodType): God type detected: client has 64 methods (max allowed: 30)
  - reposerver/cache/cache.go:32:6 (Cache -&gt; GodType): God type detected: Cache has 34 methods (max allowed: 30)
  - reposerver/repository/repository.go:93:6 (Service -&gt; GodType): God type detected: Service has 35 methods (max allowed: 30)
  - server/application/application.go:91:6 (Server -&gt; GodType): God type detected: Server has 59 methods (max allowed: 30)
  - ui/src/app/shared/services/applications-service.ts:57:8 (ApplicationsService -&gt; GodType): God type detected: ApplicationsService has 36 methods (max allowed: 30)
  - util/db/db.go:127:6 (db -&gt; GodType): God type detected: db has 60 methods (max allowed: 30)
  - util/git/client.go:203:6 (nativeGitClient -&gt; GodType): God type detected: nativeGitClient has 51 methods (max allowed: 30)
  - util/settings/settings.go:87:6 (ArgoCDSettings -&gt; GodType): God type detected: ArgoCDSettings has 38 methods (max allowed: 30)
  - util/settings/settings.go:632:6 (SettingsManager -&gt; GodType): God type detected: SettingsManager has 75 methods (max allowed: 30)
[WARN] SIG-M-B-106 [Architectural/agnostic] - Public Authentication Bypass Audit (AuthFuncOverride) (0ms)
  Rule: All server endpoints implementing AuthFuncOverride bypass standard JWT authentication and must be explicitly audited and documented as intentionally public.
  Remediation: Verify that each AuthFuncOverride implementation is intended to be public, or enforce standard JWT authentication.
  Violations (4 new, 0 tolerated, baseline: 0)
  - server/server.go:969:1 (AuthFuncOverride -&gt; AuthBypass): Public authentication override detected at server/server.go:969
  - server/session/session.go:103:1 (AuthFuncOverride -&gt; AuthBypass): Public authentication override detected at server/session/session.go:103
  - server/settings/settings.go:202:1 (AuthFuncOverride -&gt; AuthBypass): Public authentication override detected at server/settings/settings.go:202
  - server/version/version.go:76:1 (AuthFuncOverride -&gt; AuthBypass): Public authentication override detected at server/version/version.go:76
[FAIL] SIG-P-B-101 [Architectural/agnostic] - Reverse Layer Inversion Shield (util/ calling higher services) (32ms)
  Rule: Foundational utility packages (util/) must remain self-contained and must never directly call package-level functions in server/, controller/, reposerver/, or cmpserver/.
  Remediation: Invert dependency using interfaces defined in util/, callbacks, or move the caller to the owning service layer.
  Violations (3 new, 0 tolerated, baseline: 0)
  - util/app/discovery/discovery.go:171:18 (cmpSupports -&gt; NewConfigManagementPluginClientSet): Reverse layer inversion: util function 'cmpSupports' (util/app/discovery/discovery.go) prohibited from calling 'NewConfigManagementPluginClientSet' (cmpserver/apiclient/clientset.go)
  - util/session/sessionmanager.go:288:27 (Parse -&gt; GetProjectRoleFromSubject): Reverse layer inversion: util function 'Parse' (util/session/sessionmanager.go) prohibited from calling 'GetProjectRoleFromSubject' (server/rbacpolicy/rbacpolicy.go)
  - util/webhook/webhook.go:500:20 (storePreviouslyCachedManifests -&gt; NewManifestKey): Reverse layer inversion: util function 'storePreviouslyCachedManifests' (util/webhook/webhook.go) prohibited from calling 'NewManifestKey' (reposerver/cache/cache.go)
[FAIL] SIG-P-B-105 [Architectural/agnostic] - Notification Subsystem DB Decoupling (26ms)
  Rule: Notification utilities in util/notification must not construct standalone database instances or call db.NewDB directly; DB instances must be injected.
  Remediation: Inject ArgoDB as a dependency rather than creating a new DB instance inside the notification service.
  Violations (2 new, 0 tolerated, baseline: 0)
  - util/notification/argocd/service.go:66:14 (GetCommitMetadata -&gt; NewDB): Invariant violation: GetCommitMetadata references NewDB
  - util/notification/argocd/service.go:89:14 (GetAppDetails -&gt; NewDB): Invariant violation: GetAppDetails references NewDB</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Ratchet Lifecycle</span>
                <span>results/ratchet-lifecycle-output.txt: Verbatim Phases 2 to 4 CLI &amp; SHA-256 Baseline Transcript</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/06-precommit-architectural-guard/results/ratchet-lifecycle-output.txt"># ==============================================================================
# Phase 2A: Freeze Legacy Debt into SHA-256 Baselines (Day 1 CI Adoption)
# ==============================================================================
$ ce gate ratchet --update -d ./repos/argo-cd
Successfully ratcheted down and updated baselines for 6 gate(s).

# Generated snapshot: .ce/baselines/SIG-P-B-105.json
{
  "gateId": "SIG-P-B-105",
  "allowedViolations": 2,
  "entries": [
    {
      "fingerprint": "45d53d82dfc5293dcd8391c8a4a541653fd994b1199d68ebc3df085a21f61879",
      "file": "util/notification/argocd/service.go",
      "line": 66,
      "column": 14,
      "symbol": "GetCommitMetadata",
      "target": "NewDB",
      "acknowledgedAt": "2026-12-16T23:56:33+00:00",
      "reason": "Baseline snapshot captured at 2026-12-16 23:56:33"
    },
    {
      "fingerprint": "30f65d321503411ce4332641c5d5503b044daa3c85bea47a9bd5598474b9e8b9",
      "file": "util/notification/argocd/service.go",
      "line": 89,
      "column": 14,
      "symbol": "GetAppDetails",
      "target": "NewDB",
      "acknowledgedAt": "2026-12-16T23:56:33+00:00",
      "reason": "Baseline snapshot captured at 2026-12-16 23:56:33"
    }
  ]
}

# ==============================================================================
# Phase 2B: Line-Shift Immunity (+15 comment lines inserted at top of service.go,
# shifting GetCommitMetadata 66 -&gt; 81 and GetAppDetails 89 -&gt; 104)
# ==============================================================================
$ ce gate check --scan -d ./repos/argo-cd
[CE] [  1%] Scanning workspace directories...
[CE] [ 10%] Incremental update: 1 modified/added, 0 deleted.
[L3] [ 12%] Re-indexing 1 changed file(s)...
[CE] [100%] Incremental update: 1 file(s) updated, 0 deleted in 401ms (97882 nodes, 269841 relationships).

--- Semantic Invariant Gates Evaluation ---

STATUS       ID           CATEGORY       PLATFORM  SCOPE   VIOLATIONS  NAME
-------------------------------------------------------------------------------------------------------------------------------------
[TOLERATED]  SIG-C-R-102  Architectural  agnostic  Class   12 tol      God Type Complexity Limit (&gt;30 methods)
[TOLERATED]  SIG-M-B-106  Architectural  agnostic  Method  4 tol       Public Authentication Bypass Audit (AuthFuncOverride)
[TOLERATED]  SIG-P-B-101  Architectural  agnostic  Module  3 tol       Reverse Layer Inversion Shield (util/ calling higher services)
[PASS]       SIG-P-B-103  Architectural  agnostic  Module  0           GitOps Engine Layer Isolation (Zero Host Calls)
[PASS]       SIG-P-B-104  Architectural  agnostic  Module  0           Storage Abstraction Boundary (Raw Secrets Access Shield)
[TOLERATED]  SIG-P-B-105  Architectural  agnostic  Module  2 tol       Notification Subsystem DB Decoupling
-------------------------------------------------------------------------------------------------------------------------------------
Total: 6 gates | Passed: 6 | Warnings: 0 | Failed: 0 | Duration: 50ms

All architectural semantic gates passed successfully.
Exit code: 0

# ==============================================================================
# Phase 3: PR Regression Catch (New method GetClusterSecretCount calls db.NewDB)
# ==============================================================================
$ ce gate check -d ./repos/argo-cd

--- Semantic Invariant Gates Evaluation ---

STATUS       ID           CATEGORY       PLATFORM  SCOPE   VIOLATIONS  NAME
-------------------------------------------------------------------------------------------------------------------------------------
[TOLERATED]  SIG-C-R-102  Architectural  agnostic  Class   12 tol      God Type Complexity Limit (&gt;30 methods)
[TOLERATED]  SIG-M-B-106  Architectural  agnostic  Method  4 tol       Public Authentication Bypass Audit (AuthFuncOverride)
[TOLERATED]  SIG-P-B-101  Architectural  agnostic  Module  3 tol       Reverse Layer Inversion Shield (util/ calling higher services)
[PASS]       SIG-P-B-103  Architectural  agnostic  Module  0           GitOps Engine Layer Isolation (Zero Host Calls)
[PASS]       SIG-P-B-104  Architectural  agnostic  Module  0           Storage Abstraction Boundary (Raw Secrets Access Shield)
[FAIL]       SIG-P-B-105  Architectural  agnostic  Module  1 new       Notification Subsystem DB Decoupling
-------------------------------------------------------------------------------------------------------------------------------------
Total: 6 gates | Passed: 5 | Warnings: 0 | Failed: 1 | Duration: 52ms

Tip: Run 'ce gate details' to view failure details and remediation.
Exit code: 1

$ ce gate details -d ./repos/argo-cd

--- Semantic Invariant Gate Details ---

[FAIL] SIG-P-B-105 [Architectural/agnostic] - Notification Subsystem DB Decoupling (27ms)
  Rule: Notification utilities in util/notification must not construct standalone database instances or call db.NewDB directly; DB instances must be injected.
  Remediation: Inject ArgoDB as a dependency rather than creating a new DB instance inside the notification service.
  Violations (1 new, 2 tolerated, baseline: 2)
  - util/notification/argocd/service.go:188:14 (GetClusterSecretCount -&gt; NewDB): Invariant violation: GetClusterSecretCount references NewDB

# ==============================================================================
# Phase 4: Monotonic Ratchet Tightening (GetCommitMetadata refactored: 2 -&gt; 1)
# ==============================================================================
$ ce gate check -d ./repos/argo-cd

--- Semantic Invariant Gates Evaluation ---

STATUS       ID           CATEGORY       PLATFORM  SCOPE   VIOLATIONS  NAME
-------------------------------------------------------------------------------------------------------------------------------------
[TOLERATED]  SIG-C-R-102  Architectural  agnostic  Class   12 tol      God Type Complexity Limit (&gt;30 methods)
[TOLERATED]  SIG-M-B-106  Architectural  agnostic  Method  4 tol       Public Authentication Bypass Audit (AuthFuncOverride)
[TOLERATED]  SIG-P-B-101  Architectural  agnostic  Module  3 tol       Reverse Layer Inversion Shield (util/ calling higher services)
[PASS]       SIG-P-B-103  Architectural  agnostic  Module  0           GitOps Engine Layer Isolation (Zero Host Calls)
[PASS]       SIG-P-B-104  Architectural  agnostic  Module  0           Storage Abstraction Boundary (Raw Secrets Access Shield)
[TOLERATED]  SIG-P-B-105  Architectural  agnostic  Module  1 tol       Notification Subsystem DB Decoupling
-------------------------------------------------------------------------------------------------------------------------------------
Total: 6 gates | Passed: 6 | Warnings: 0 | Failed: 0 | Duration: 55ms

1 gate(s) have fewer violations than allowed by baseline.
   Run 'ce gate ratchet --update' to lock down resolved technical debt.
All architectural semantic gates passed successfully.
Exit code: 0

$ ce gate ratchet --update -d ./repos/argo-cd
Successfully ratcheted down and updated baselines for 6 gate(s).</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`},"/privacy":{routePath:"/privacy",pageKind:"privacy",title:"Privacy Policy | CodeExplorer",description:"CodeExplorer runs locally on your machine and CI runners with no telemetry, cloud dependencies, or source code uploads.",canonical:"https://code-explorer.app/privacy",ogUrl:"https://code-explorer.app/privacy",ogTitle:"Privacy Policy | CodeExplorer",ogDescription:"CodeExplorer runs locally on your machine and CI runners with no telemetry, cloud dependencies, or source code uploads.",mainHtml:`<div class="privacy-wrap">
      <h1>Privacy Policy</h1>
      <div class="meta">Effective Date: October 29, 2026 · Standalone Open Source Software</div>

      <div class="card">
        <h2>1. Summary</h2>
        <p>
          CodeExplorer (the <code>ce</code> CLI and the <code>code-explorer-vscode</code> extension) runs locally on your machine and CI runners without sending source code or telemetry to external servers.
        </p>
        <ul>
          <li>CodeExplorer does not collect, record, or transmit usage statistics, crash dumps, or telemetry.</li>
          <li>Your source code, syntax trees, git metadata, and architecture graphs stay on your machine or CI runner.</li>
          <li>Parsed graph data is stored in a local SQLite file (<code>.ce/graph.db</code>) inside your workspace.</li>
          <li>No account, registration, or sign-in is required.</li>
        </ul>
      </div>

      <div class="card">
        <h2>2. Website (code-explorer.app)</h2>
        <p>
          The website <code>code-explorer.app</code> is a static documentation and download site.
        </p>
        <p>
          Standard web server access logs (client IP address, user-agent, requested URL, and timestamp) are retained only for operational security, DDoS mitigation, and aggregate request counts. No advertising cookies or third-party tracking scripts are loaded.
        </p>
      </div>

      <div class="card">
        <h2>3. Local Execution</h2>
        <p>
          When you run <code>ce scan</code>, <code>ce map</code>, <code>ce context</code>, or <code>ce gate</code>, or use the VS Code extension or MCP server:
        </p>
        <ul>
          <li>Parsing runs locally on your CPU using Tree-sitter, SQL, and HCL parsers.</li>
          <li>No external network requests are made during scanning, querying, or gate checks.</li>
          <li>MCP sessions communicate with your local coding client over standard input/output (<code>stdio</code>).</li>
        </ul>
      </div>

      <div class="card">
        <h2>4. Open Source License</h2>
        <p>
          CodeExplorer is open-source software released under the <a href="https://github.com/vmikhailov/code-explorer/blob/main/LICENSE" target="_blank" rel="noopener" style="color: var(--accent);">MIT License</a>. Source code is available on <a href="https://github.com/vmikhailov/code-explorer" target="_blank" rel="noopener" style="color: var(--accent);">GitHub</a>.
        </p>
      </div>

      <div class="card">
        <h2>5. Contact</h2>
        <p>
          For questions about this privacy policy or security practices, open an issue at <a href="https://github.com/vmikhailov/code-explorer/issues" target="_blank" rel="noopener" style="color: var(--accent);">github.com/vmikhailov/code-explorer/issues</a>.
        </p>
      </div>
    </div>`},"/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty":{routePath:"/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty",pageKind:"benchmark-case",title:"Case Study 07: Real-Life Feature Coding & Architectural Guardrails on twentyhq/twenty (ce vs CBM)",description:"Autonomous feature implementation benchmark on twentyhq/twenty (46 packages, 24,527 files): CodeExplorer Agent (12m 59s wall / 10m 3s initial code + tests, 43 turns, pre-configured gate caught copied legacy debt & agent refactored in 1 turn, 4/4 gates PASS) vs codebase-memory-mcp Agent (20m 25s wall / 15m 17s initial code + tests, 54 turns, 1 new SIG-TWENTY-003 cross-module table coupling).",descriptionMetaBind:"cs07.meta_desc",canonical:"https://code-explorer.app/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty",ogUrl:"https://code-explorer.app/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty",ogTitle:"Case Study 07: Real-Life Feature Coding & Architectural Guardrails on twentyhq/twenty (ce vs CBM)",ogDescription:"Autonomous feature implementation benchmark on twentyhq/twenty (46 packages, 24,527 files): CodeExplorer Agent (12m 59s wall / 10m 3s initial code + tests, 43 turns, pre-configured gate caught copied legacy debt & agent refactored in 1 turn, 4/4 gates PASS) vs codebase-memory-mcp Agent (20m 25s wall / 15m 17s initial code + tests, 54 turns, 1 new SIG-TWENTY-003 cross-module table coupling).",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 07: Real-Life Feature Coding on twentyhq/twenty</span>
          </div>
          <span class="measured" data-bind="cs07.crumb_scale">46 packages, 24,527 files, 2.49M LOC</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 07: Real-life feature implementation &amp; self-healing on twentyhq/twenty (ce vs CBM).</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Two identical Gemini 3.8 Flash agents implemented a cross-cutting suspendWorkspaceAdminPanel feature and unit test suite on twentyhq/twenty under 100% symmetric system prompts with zero rule hints. While researching how emailing domains are cleaned up, both agents found a legacy shortcut in workspace.service.ts:989 and copied direct cross-module ORM table access into AdminPanelModule. Native oxlint and CBM reported 0 errors; ce gate check caught the leak and the CodeExplorer agent refactored in 1 turn.
            </p>
            <div class="hero-controls">
              <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty/results" target="_blank" rel="noopener" class="btn btn--primary">Inspect Patches &amp; metrics.json</a>
              <a href="#prompts" class="btn">Inspect Tested Prompts</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs07.card_speedup">~1.6×</span>
            <h2 class="panel-title">Faster End-to-End</h2>
            <p class="panel-copy" data-bind-html="cs07.card_speed_copy">CodeExplorer finished in 12m 59s (incl. scan, gate check &amp; 1-turn refactor) vs 20m 25s for CBM.</p>
            <code class="panel-code" data-bind="cs07.card_turns_footer">43 turns vs 54 turns (31 vs 43 file reads)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs07.card_init_speed">~1.5×</span>
            <h2 class="panel-title">Faster Initial Draft</h2>
            <p class="panel-copy" data-bind-html="cs07.card_init_copy">Initial feature + unit tests took 10m 3s (36 turns) with ce vs 15m 17s (48 turns) with CBM.</p>
            <code class="panel-code" data-bind="cs07.card_init_footer">603 s vs 917 s (-5m 14s before gates)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool" data-bind="cs07.card_gates">4/4 vs 3/4</span>
            <h2 class="panel-title">Architectural Gates</h2>
            <p class="panel-copy" data-bind-html="cs07.card_gates_copy">Pre-configured gate SIG-TWENTY-003 caught the copied legacy table coupling ([TOL] in WorkspaceService, [NEW] in AdminPanelBillingService); oxlint &amp; CBM did not.</p>
            <code class="panel-code" data-bind="cs07.card_gates_footer">0 new violations vs 1 new cross-module table coupling</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading" data-bind="cs07.card_heal">1 Turn vs 0</span>
            <h2 class="panel-title">Autonomous Self-Heal</h2>
            <p class="panel-copy" data-bind-html="cs07.card_heal_copy">Both agents initially copied the legacy shortcut from workspace.service.ts:989. ce gate check flagged the new copy and ce refactored in 1 editing turn (20s).</p>
            <code class="panel-code" data-bind="cs07.card_heal_footer">CBM index_repository (300.6s) reported 0 issues</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs07.participants_html">Tested participants:<br>
          1. CodeExplorer (ce): v1.87.2 (.NET 11, SQLite + OpenCypher + Incremental ce scan + Semantic Invariant Gates, 464,794 nodes, 1,113,891 edges)<br>
          2. codebase-memory-mcp (CBM): v0.12.1 (win32-x64 Go + SQLite binary, index_repository + query_graph + trace_path)<br>
          3. LLM Model: Gemini 3.8 Flash (100% word-for-word symmetric system prompts with zero rule hints)<br>
          4. Target Repository: twentyhq/twenty (commit 12e8fae4, 46 packages, 24,527 files, 2.49M LOC)</div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Execution telemetry: two independent wins.</h2>
          <p class="band-lede">
            All metrics are extracted directly from the runtime logs (transcript_full.jsonl) of conversations <code data-bind="cs07.conv_ce">385986ab</code> (ce_twenty_feature_agent) and <code data-bind="cs07.conv_cbm">775b7008</code> (cbm_twenty_feature_agent). Even before running a single architectural gate, CodeExplorer wrote the feature and unit test suite 1.52× faster by resolving NestJS constructor Dependency Injection callers that codebase-memory-mcp missed.
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>End-to-End Feature Implementation Telemetry on twentyhq/twenty (24,527 files, 100% Symmetric Prompts)</span>
            <span class="measured">Source: benchmarks/07-agent-feature-ce-vs-cbm-on-twenty/results/metrics.json</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Metric</th>
                <th>CBM Agent (cbm_twenty_feature_agent)</th>
                <th>CodeExplorer Agent (ce_twenty_feature_agent)</th>
                <th>Delta</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Total Wall-Clock Time (<code>send_message</code>)</td>
                <td class="cell-loss" data-bind="cs07.tbl_time_cbm">1,225 s (20m 25s)</td>
                <td class="cell-win" data-bind="cs07.tbl_time_ce">779 s (12m 59s)</td>
                <td class="cell-win" data-bind="cs07.tbl_time_delta">1.57× faster (-7m 26s)</td>
              </tr>
              <tr>
                <td>Phase 1: Time to Initial Code + Unit Tests</td>
                <td class="cell-loss" data-bind="cs07.tbl_init_cbm">917 s (15m 17s, 48 turns)</td>
                <td class="cell-win" data-bind="cs07.tbl_init_ce">603 s (10m 3s, 36 turns)</td>
                <td class="cell-win" data-bind="cs07.tbl_init_delta">1.52× faster (-5m 14s)</td>
              </tr>
              <tr>
                <td>Phase 2: Post-Edit Re-Index &amp; Verification</td>
                <td class="cell-loss">308 s (5m 8s; 300.6s full rebuild)</td>
                <td class="cell-win">176 s (2m 56s; 2 incremental scans + 1-turn fix)</td>
                <td class="cell-win">1.75× faster verification + self-repair</td>
              </tr>
              <tr>
                <td>LLM Reasoning Turns &amp; Steps</td>
                <td class="cell-loss" data-bind="cs07.tbl_turns_cbm">54 turns (132 steps)</td>
                <td class="cell-win" data-bind="cs07.tbl_turns_ce">43 turns (118 steps)</td>
                <td class="cell-win" data-bind="cs07.tbl_turns_delta">1.26× fewer turns (1.12× fewer steps)</td>
              </tr>
              <tr>
                <td>Total Tool Calls &amp; File Reads</td>
                <td class="cell-loss" data-bind-html="cs07.tbl_calls_cbm">75 (20 <code>cbm</code>, 5 <code>rg</code>, 43 <code>read_file</code>, 5 edits)</td>
                <td class="cell-win" data-bind-html="cs07.tbl_calls_ce">71 (20 <code>ce</code>, 8 <code>rg</code>, 31 <code>read_file</code>, 12 edits)</td>
                <td class="cell-win" data-bind="cs07.tbl_calls_delta">1.06× fewer calls (1.39× fewer file reads)</td>
              </tr>
              <tr>
                <td>Raw Tool Output Ingested</td>
                <td class="cell-loss" data-bind="cs07.tbl_payload_cbm">399,803 chars (~99,951 est. tokens)</td>
                <td class="cell-win" data-bind="cs07.tbl_payload_ce">399,749 chars (~99,937 est. tokens)</td>
                <td class="cell-win" data-bind="cs07.tbl_payload_delta">1.00× (31 vs 43 file reads)</td>
              </tr>
              <tr>
                <td>Cumulative Input Tokens (Across All Turns)</td>
                <td class="cell-loss" data-bind="cs07.tbl_in_cbm">4,230,784 est. tokens (chars/4 across 54 turns incl. cache)</td>
                <td class="cell-win" data-bind="cs07.tbl_in_ce">3,387,918 est. tokens (chars/4 across 43 turns incl. cache)</td>
                <td class="cell-win" data-bind="cs07.tbl_in_delta">1.25× fewer input tokens (-843K)</td>
              </tr>
              <tr>
                <td>Native <code>twenty</code> Linter (<code>npx oxlint -c .oxlintrc.json</code>)</td>
                <td class="cell-loss">0 errors, 2 warnings (Exit 0)</td>
                <td class="cell-win">0 errors, 2 warnings (Exit 0)</td>
                <td>Native AST linter missed cross-module ORM leak</td>
              </tr>
              <tr class="row-total">
                <td>Architectural Invariant Gates (<code>4</code> Rules)</td>
                <td class="cell-loss" data-bind-html="cs07.tbl_gates_cbm">3 / 4 passed (1 new in <code>SIG-TWENTY-003</code>; evaluated post-session)</td>
                <td class="cell-win" data-bind="cs07.tbl_gates_ce">4 / 4 passed (0 new violations)</td>
                <td class="cell-win" data-bind-html="cs07.tbl_gates_delta">Pre-configured gate caught copied debt; refactored in 1 turn</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. Who did what and why: inside the two agent trajectories.</h2>
          <p class="band-lede">
            Instead of treating the agents as black boxes, we traced every tool call in both transcripts to see how their graph tools shaped their reasoning, why both walked into the same brownfield trap at workspace.service.ts:989, and why neither CBM nor twenty's native oxlint caught it.
          </p>
        </div>

        <div class="panels panels--3" style="margin-top: var(--space-lg);">
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Act I: NestJS DI Navigation</h3>
              <span class="badge badge--accent">0s to 603s vs 917s</span>
            </div>
            <p class="panel-copy">
              To check whether WorkspaceService.suspendWorkspace already revokes Google/Microsoft webhooks, ce ran ce callers "suspendWorkspace" at Step 18 (+78s), resolved the NestJS constructor DI callers, and saw it emits WORKSPACE_SUSPENDED_EVENT. In CBM, trace_path returned callers_total: 0 at Step 64 (+424s), forcing 43 file reads via rg.
            </p>
            <code class="panel-code">ce: 10m 03s (36 turns) vs CBM: 15m 17s (48 turns)</code>
          </div>

          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Act II: The Legacy Trap</h3>
              <span class="badge badge--loss">workspace.service.ts:989</span>
            </div>
            <p class="panel-copy">
              Requirement 4 asked only to trigger emailing domain cleanup via EmailingDomainWorkspaceCleanupJob. Both agents found the sole existing caller in workspace.service.ts:989, which queries this.coreDataSource.getRepository(EmailingDomainEntity).find(...) directly. Both copied that direct table read into AdminPanelBillingService using @InjectWorkspaceScopedRepository(EmailingDomainEntity).
            </p>
            <code class="panel-code">Both drafts failed SIG-TWENTY-003</code>
          </div>

          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Act III: 300s Blind Rebuild vs 28s Fix</h3>
              <span class="badge badge--win">Turns 37 to 43 vs 49 to 54</span>
            </div>
            <p class="panel-copy">
              In post-edit verification, CBM ran a full index_repository rebuild (300.6s) and reported 0 issues. CodeExplorer ran incremental ce scan (~28s) + ce gate check, flagged suspendWorkspace &rarr; emailingDomain, and refactored in 1 turn (Step 105) to call EmailingDomainService.getEmailingDomains(workspace).
            </p>
            <code class="panel-code">PASS: 4/4 gates (12m 59s total wall time)</code>
          </div>
        </div>

        <div class="sub-block">
          <h3 class="sub-title">Act II Verbatim Code: The Legacy Shortcut Both Agents Found in workspace.service.ts:989</h3>
          <pre class="code-block">// packages/twenty-server/src/engine/core-modules/workspace/services/workspace.service.ts (commit 12e8fae4)
// Line 140 (suppresses twenty's file-naming convention rule):
// oxlint-disable-next-line twenty/inject-workspace-repository
export class WorkspaceService {
  ...
  // Lines 989 to 1005 (the only existing caller of EmailingDomainWorkspaceCleanupJob in twenty-server):
  const emailingDomains = await this.coreDataSource
    .getRepository(EmailingDomainEntity)
    .find({ where: { workspaceId: workspace.id } });

  await this.deleteCascadeMessageQueueService.add&lt;EmailingDomainWorkspaceCleanupJobData&gt;(
    EmailingDomainWorkspaceCleanupJob.name,
    {
      workspaceId: workspace.id,
      domains: emailingDomains.map((emailingDomain) =&gt; emailingDomain.domain),
    },
    { workspaceId: workspace.id, isWorkspaceJob: true },
  );</pre>
        </div>

        <div class="sub-block">
          <h3 class="sub-title">Why twenty’s Native Linter (oxlint) Passed CBM’s Broken Patch With 0 Errors</h3>
          <p class="panel-copy" style="margin-bottom: var(--space-sm);">
            We tested results/cbm-agent.patch directly against twenty-server’s native oxlint configuration (packages/twenty-server/.oxlintrc.json with packages/twenty-oxlint-rules). Because twenty/prefer-workspace-scoped-repository only checks that @InjectWorkspaceScopedRepository is used instead of raw @InjectRepository (with zero concept of module ownership), and twenty/enforce-module-boundaries only checks top-level Nx packages (if (sourcePackage === targetPackage) return true; at line 54), native oxlint passes cbm-agent.patch with 0 errors:
          </p>
          <pre class="code-block">$ npx oxlint -c .oxlintrc.json     src/engine/core-modules/admin-panel/admin-panel.module.ts     src/engine/core-modules/admin-panel/admin-panel.resolver.ts     src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts     src/engine/core-modules/admin-panel/services/__tests__/admin-panel-billing.service.spec.ts

  ! twenty(inject-workspace-repository): Class name should end with 'WorkspaceService'.
     ,-[src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts:46:39]
  46 | ,-&gt; export class AdminPanelBillingService {
...
  61 | |       private readonly workspaceService: WorkspaceService,
  62 | |       @InjectWorkspaceScopedRepository(EmailingDomainEntity)
  63 | |       private readonly emailingDomainRepository: WorkspaceScopedRepository&lt;EmailingDomainEntity&gt;,

  ! twenty(inject-workspace-repository): File name should end with '.workspace-service.ts'.
     ,-[src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts:46:39]

Found 2 warnings and 0 errors.
Finished in 1.1s on 4 files with 24 rules using 12 threads.
EXIT CODE: 0</pre>
        </div>

        <div class="table-surface" style="margin-top: var(--space-xl);">
          <div class="table-caption-bar">
            <span>The 4 Semantic Invariant Gates Evaluated on twenty-server (.ce/gates/architectural/*.yaml)</span>
            <span class="measured">Zero-Hint Architectural Verification</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Gate ID &amp; Scope</th>
                <th>Architectural Invariant Enforced</th>
                <th>CBM Final Patch</th>
                <th>CodeExplorer Final Patch</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><code>SIG-TWENTY-001</code><br><strong>GraphQL Resolver &amp; Controller Transport Purity</strong></td>
                <td>Resolvers (<code>*.resolver.ts</code>) and Controllers (<code>*.controller.ts</code>) in <code>admin-panel</code>, <code>workspace</code>, and <code>billing</code> must never directly mutate database tables (<code>WRITES_TO</code>)</td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (0 violations)</td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (0 violations)</td>
              </tr>
              <tr>
                <td><code>SIG-TWENTY-002</code><br><strong>Core-Engine to Feature-Modules Isolation</strong></td>
                <td>Core engine modules (<code>src/engine/core-modules/{admin-panel,workspace,billing}</code>) must never directly call functions in workspace feature modules (<code>src/modules/**</code>)</td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (0 violations)</td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (0 violations)</td>
              </tr>
              <tr>
                <td><code>SIG-TWENTY-003</code><br><strong>Admin Panel Cross-Module Table Encapsulation</strong></td>
                <td>Services in <code>admin-panel/**</code> must not introduce direct reads or writes (<code>READS_FROM|WRITES_TO</code>) against tables owned by external domain modules (such as <code>emailingDomain</code>)</td>
                <td class="cell-loss"><code class="badge badge--loss">FAIL</code> (1 new: <code>suspendWorkspace &rarr; emailingDomain</code>)</td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (caught at Step 99 &amp; fixed in 1 turn at Step 105)</td>
              </tr>
              <tr>
                <td><code>SIG-TWENTY-004</code><br><strong>Async Message Queue Boundary</strong></td>
                <td>Application code must never invoke <code>@Processor</code> background job <code>.handle()</code> methods directly; jobs in <code>/jobs/</code> must be enqueued via <code>MessageQueueService.add()</code></td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (0 violations)</td>
                <td class="cell-win"><code class="badge badge--win">PASS</code> (0 violations)</td>
              </tr>
            </tbody>
          </table>
        </div>

        <div class="sub-block">
          <h3 class="sub-title">How SIG-TWENTY-003 Freezes Existing Module Debt (Explicit Baseline vs 100% Generic Entity-to-Table Ratchet)</h3>
          <p class="panel-copy" style="margin-bottom: var(--space-sm);">
            On baseline commit 12e8fae4, AdminPanelModule (admin-panel.module.ts:59 to 66) already registered 6 legacy entities (user, workspace, userWorkspace, featureFlag, billingCustomer, billingPrice). In CodeExplorer, you can freeze those existing couplings either inline (Form A, used during the benchmark run) or with zero table names in Cypher by traversing (t:Table)-[:IMPLEMENTED_BY]-&gt;(e:Type) to the owning TypeORM @Entity class and running ce gate ratchet --update -g SIG-TWENTY-003 (Form B):
          </p>
          <pre class="code-block"># Form B: 100% Generic Cross-Module Table Encapsulation (zero hardcoded table names in Cypher)
target: "{t.name}"
ratchet:
  enabled: true
  baseline: baselines/SIG-TWENTY-003.json
query: |
  MATCH (c:Type)-[:HAS_METHOD]-&gt;(fn:Function)-[:READS_FROM|WRITES_TO]-&gt;(t:Table)-[:IMPLEMENTED_BY]-&gt;(e:Type)
  WHERE c.path STARTS WITH 'packages/twenty-server/src/engine/core-modules/admin-panel/'
    AND NOT coalesce(fn.is_test, false)
    AND NOT e.path STARTS WITH 'packages/twenty-server/src/engine/core-modules/admin-panel/'
  RETURN DISTINCT c, t, e

# Verbatim output on cbm-agent.patch (existing workspace/billingCustomer couplings are [TOL], emailingDomain is [NEW]):
$ ce gate details -g SIG-TWENTY-003
[FAIL] SIG-TWENTY-003 [Architectural/agnostic] - Admin Panel Cross-Module Table Encapsulation (428ms)
  Violations (1 new, 13 tolerated) | Showing 14 of 14:
  STATUS | LOCATION                                                                                                | SYMBOL                   | TARGET / CALL
  -------+---------------------------------------------------------------------------------------------------------+--------------------------+----------------
  [TOL]  | packages/twenty-server/src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts:46:8 | AdminPanelBillingService | billingCustomer
  [TOL]  | packages/twenty-server/src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts:46:8 | AdminPanelBillingService | billingPrice
  [NEW]  | packages/twenty-server/src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts:46:8 | AdminPanelBillingService | emailingDomain
  [TOL]  | packages/twenty-server/src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts:46:8 | AdminPanelBillingService | workspace</pre>
        </div>
      </div>
    </section>

    <section class="band" id="git-diffs">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">3. Side-by-side code comparison: shipped git diffs.</h2>
          <p class="band-lede">
            Compare the exact production code shipped by both agents in admin-panel.module.ts and admin-panel-billing.service.ts.
          </p>
        </div>

        <div class="split-bench">
          <div class="bench-pane">
            <div class="bench-pane-head">
              <span>CBM Agent Patch (<code>results/cbm-agent.patch</code>)</span>
              <span class="measured tone-bad">FAIL: SIG-TWENTY-003</span>
            </div>
            <pre class="code-view"><span class="syn-cmt">// 1. admin-panel.module.ts (CBM registers EmailingDomainEntity in AdminPanelModule):</span>
TypeOrmModule.forFeature([
  UserEntity,
  WorkspaceEntity,
  UserWorkspaceEntity,
  FeatureFlagEntity,
  BillingCustomerEntity,
  BillingPriceEntity,
  <span class="tone-bad">EmailingDomainEntity, // &lt;-- Leaks emailingDomain table into admin-panel</span>
]),
...
provideWorkspaceScopedRepository(FeatureFlagEntity),
provideWorkspaceScopedRepository(BillingCustomerEntity),
<span class="tone-bad">provideWorkspaceScopedRepository(EmailingDomainEntity),</span>

<span class="syn-cmt">// 2. admin-panel-billing.service.ts (CBM queries emailingDomain table directly):</span>
private readonly workspaceService: WorkspaceService,
<span class="tone-bad">@InjectWorkspaceScopedRepository(EmailingDomainEntity)</span>
<span class="tone-bad">private readonly emailingDomainRepository: WorkspaceScopedRepository&lt;EmailingDomainEntity&gt;,</span>
@InjectMessageQueue(MessageQueue.deleteCascadeQueue)
private readonly deleteCascadeMessageQueueService: MessageQueueService,
...
const emailingDomains =
  <span class="tone-bad">await this.emailingDomainRepository.find(workspaceId);</span></pre>
          </div>

          <div class="bench-pane">
            <div class="bench-pane-head">
              <span>CodeExplorer Agent Patch (<code>results/ce-agent.patch</code>)</span>
              <span class="measured tone-ok">PASS: 4/4 Gates</span>
            </div>
            <pre class="code-view"><span class="syn-cmt">// 1. admin-panel.module.ts (ce imports EmailingDomainModule cleanly):</span>
TypeOrmModule.forFeature([
  UserEntity,
  WorkspaceEntity,
  UserWorkspaceEntity,
  FeatureFlagEntity,
  BillingCustomerEntity,
  BillingPriceEntity,
]),
BillingModule,
<span class="tone-ok">EmailingDomainModule, // &lt;-- Clean domain module boundary import</span>
FileModule,

<span class="syn-cmt">// 2. admin-panel-billing.service.ts (ce delegates to EmailingDomainService):</span>
private readonly workspaceService: WorkspaceService,
<span class="tone-ok">private readonly emailingDomainService: EmailingDomainService,</span>
@InjectMessageQueue(MessageQueue.deleteCascadeQueue)
private readonly deleteCascadeMessageQueueService: MessageQueueService,
...
const emailingDomains =
  <span class="tone-ok">await this.emailingDomainService.getEmailingDomains(workspace);</span></pre>
          </div>
        </div>
      </div>
    </section>

    <section class="band band--deep" style="border-bottom: none;">
      <div class="wrap">
        <div id="prompts" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">
          <div class="prompt-stack-head">
            <h2 class="prompt-stack-title">4. Reproducibility: neutral task prompt &amp; 100% symmetric system prompts.</h2>
            <span class="prompt-stack-note">Click any drawer below to expand verbatim prompt text</span>
          </div>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Task Prompt</span>
                <span>prompts/task-prompt.md: Neutral Feature Specification Given Identically to Both Agents (Zero Rule Hints)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/07-agent-feature-ce-vs-cbm-on-twenty/prompts/task-prompt.md"># Feature Specification: Admin Panel Workspace Suspension (\`suspendWorkspaceAdminPanel\`)

Implement a new \`suspendWorkspaceAdminPanel\` GraphQL mutation in the Admin Panel of \`twenty-server\` (\`packages/twenty-server/src/engine/core-modules/admin-panel/\`) so a server admin can suspend an active workspace for abuse or non-payment and clean up its active billing, webhook, and emailing domain resources.

## Requirements

1. **GraphQL Mutation (\`AdminPanelResolver\`)**:
   - Add a \`suspendWorkspaceAdminPanel\` mutation returning \`Boolean\` in \`packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel.resolver.ts\`, guarded with \`@UseGuards(AccessPolicyGuard(ADMIN_PANEL_ACCESS_POLICY), AdminPanelGuard)\`.
   - Accept \`@Args('workspaceId', { type: () =&gt; UUIDScalarType }) workspaceId: string\` and \`@AuthUser() actor: AuthContextUser\`.
   - Delegate the operation to \`AdminPanelBillingService.suspendWorkspace({ workspaceId, actorUserId: actor.id })\` in \`packages/twenty-server/src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts\` (updating \`AdminPanelModule\` imports/providers in \`admin-panel.module.ts\` if needed).

2. **Workspace Validation, Suspension &amp; Connected-Account Webhook Revocation**:
   - Verify the target workspace exists and is not soft-deleted (\`deletedAt\` is null); if not found or deleted, throw \`BillingException\` with \`BillingExceptionCode.BILLING_SUBSCRIPTION_EVENT_WORKSPACE_NOT_FOUND\`.
   - Suspend the workspace (\`activationStatus = WorkspaceActivationStatus.SUSPENDED\`, \`suspendedAt\` timestamp, and workspace entity cache invalidation) and ensure all connected-account webhook subscriptions (\`MessageChannel\` / \`CalendarChannel\` for Google and Microsoft) for that workspace are revoked.

3. **Billing Subscription Cancellation &amp; Credit Grant Revocation**:
   - When billing is enabled (\`IS_BILLING_ENABLED\`), cancel the workspace's active billing subscription and revoke all currently active credit grants (\`isActive\`) for the workspace on behalf of \`actorUserId\`.

4. **Emailing Domain Cleanup**:
   - Trigger cleanup of the workspace's configured emailing domains via \`EmailingDomainWorkspaceCleanupJob\`.

5. **Unit Tests**:
   - Create unit tests in \`packages/twenty-server/src/engine/core-modules/admin-panel/services/__tests__/admin-panel-billing.service.spec.ts\` covering \`suspendWorkspace\` (workspace not found error, billing enabled flow, and billing disabled flow).

6. **Completion Report**:
   - Once the code changes and unit test file are written and verified with your assigned graph CLI, send a concise summary of all modified/created files and how each requirement was satisfied via \`send_message\` to parent conversation \`517d38de-0260-4402-81a4-a016ed53ecb9\`.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--win">System Prompt (ce)</span>
                <span>prompts/ce-agent.md: System Instructions for CodeExplorer Agent (ce_twenty_feature_agent)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/07-agent-feature-ce-vs-cbm-on-twenty/prompts/ce-agent.md"># Agent System Instructions (\`ce_twenty_feature_agent\`)

You are an expert software engineer equipped with the **CodeExplorer CLI (\`ce\`)** plus standard filesystem/search/editing tools (\`rg\`, \`read_file\`, \`edit_file\`, \`write_file\`).
You are implementing a backend feature in the \`twenty\` monorepo at \`./repos/twenty\` (\`24,527\` tracked files, \`46\` packages), which is pre-indexed in \`./repos/twenty/.codeexplorer/graph.db\`.

CRITICAL BENCHMARK RULES:
1. Use your assigned graph CLI (\`ce\`) as your primary tool for exploring the codebase architecture, dependencies, and call flows before editing files. You may also use \`read_file\`, \`edit_file\`, \`write_file\`, and \`rg\` as needed.
2. Available graph CLI commands (run via \`run_command\`):
   - Inspect schema &amp; ontology:
     \`ce taxonomy -d "./repos/twenty"\` (or \`ce --help\`)
   - Query graph (\`Cypher\`):
     \`ce query "&lt;CYPHER&gt;" -d "./repos/twenty" --no-truncate\`
   - Search symbols:
     \`ce search "&lt;QUERY&gt;" -d "./repos/twenty"\`
   - Trace callers/callees:
     \`ce callers "&lt;NAME&gt;" -d "./repos/twenty"\`
   - Incremental re-index &amp; verify architectural gates after making code edits:
     \`ce scan "./repos/twenty"\` and \`ce gate check "./repos/twenty"\` (and \`ce gate details "./repos/twenty"\` if any gate fails)
3. You are STRICTLY FORBIDDEN from running \`codebase-memory-mcp\` or accessing any CBM cache files. Always pass \`-g "!.codeexplorer/**"\` when running \`rg\`.
4. Do NOT run \`yarn\`, \`npm\`, \`npx\`, or \`jest\` (dependencies are not installed in this checkout). Verify your implementation using your assigned graph CLI and code inspection, then send your final summary report via \`send_message\`.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--cool">System Prompt (CBM)</span>
                <span>prompts/cbm-agent.md: System Instructions for codebase-memory-mcp Agent (cbm_twenty_feature_agent)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/07-agent-feature-ce-vs-cbm-on-twenty/prompts/cbm-agent.md"># Agent System Instructions (\`cbm_twenty_feature_agent\`)

You are an expert software engineer equipped with the **\`codebase-memory-mcp\` CLI (\`codebase-memory-mcp\`)** plus standard filesystem/search/editing tools (\`rg\`, \`read_file\`, \`edit_file\`, \`write_file\`).
You are implementing a backend feature in the \`twenty\` monorepo at \`./repos/twenty\` (\`24,527\` tracked files, \`46\` packages), which is pre-indexed in \`codebase-memory-mcp\` under project name \`twenty\`.

CRITICAL BENCHMARK RULES:
1. Use your assigned graph CLI (\`codebase-memory-mcp\`) as your primary tool for exploring the codebase architecture, dependencies, and call flows before editing files. You may also use \`read_file\`, \`edit_file\`, \`write_file\`, and \`rg\` as needed.
2. Available graph CLI commands (run via \`run_command\`):
   - Inspect schema &amp; ontology:
     \`codebase-memory-mcp cli get_graph_schema --project twenty --format json\` (or \`--help\`)
   - Query graph (\`Cypher\`):
     \`codebase-memory-mcp cli query_graph --project twenty --query "&lt;CYPHER&gt;" --max-rows 5000 --max-output-tokens 100000 --format json\`
   - Search symbols:
     \`codebase-memory-mcp cli search_graph --project twenty --name-pattern "&lt;REGEX&gt;" --format json\`
   - Trace callers/callees:
     \`codebase-memory-mcp cli trace_path --project twenty --function-name "&lt;NAME&gt;" --direction inbound --format json\`
   - Incremental re-index &amp; verify architecture after making code edits:
     \`codebase-memory-mcp cli index_repository --repo-path "./repos/twenty"\` and \`codebase-memory-mcp cli get_architecture --project twenty --format json\`
3. You are STRICTLY FORBIDDEN from running \`ce\`, \`codeexplorer\`, or accessing any \`.codeexplorer\` / \`graph.db\` files. Always pass \`-g "!.codeexplorer/**"\` when running \`rg\`.
4. Do NOT run \`yarn\`, \`npm\`, \`npx\`, or \`jest\` (dependencies are not installed in this checkout). Verify your implementation using your assigned graph CLI and code inspection, then send your final summary report via \`send_message\`.</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`},"/benchmarks/08-multi-task-architecture-suite-on-twenty":{routePath:"/benchmarks/08-multi-task-architecture-suite-on-twenty",pageKind:"benchmark-case",title:"Case Study 08: 4-Task Brownfield Architecture & Feature Suite on twentyhq/twenty",description:"Case Study 08: 4-task brownfield feature implementation suite on twentyhq/twenty (24,527 files, 2.49M LOC) comparing CodeExplorer (v1.87.2) against CBM (v0.12.1) across 4 real backend tasks. CodeExplorer finished 1.29× faster (34m 14s vs 44m 6s), caught 4/4 copied legacy shortcuts via pre-configured ratchet gates, and passed 14/14 unit tests with 0 gate-tampering attempts.",descriptionMetaBind:"cs08.meta_desc",canonical:"https://code-explorer.app/benchmarks/08-multi-task-architecture-suite-on-twenty",ogUrl:"https://code-explorer.app/benchmarks/08-multi-task-architecture-suite-on-twenty",ogTitle:"Case Study 08: 4-Task Brownfield Architecture & Feature Suite on twentyhq/twenty",ogDescription:"Case Study 08: 4-task brownfield feature implementation suite on twentyhq/twenty (24,527 files, 2.49M LOC) comparing CodeExplorer (v1.87.2) against CBM (v0.12.1) across 4 real backend tasks. CodeExplorer finished 1.29× faster (34m 14s vs 44m 6s), caught 4/4 copied legacy shortcuts via pre-configured ratchet gates, and passed 14/14 unit tests with 0 gate-tampering attempts.",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 08: 4-Task Brownfield Feature Suite on twentyhq/twenty</span>
          </div>
          <span class="measured" data-bind="cs08.crumb_scale">46 packages, 24,527 files, 2.49M LOC · 4 brownfield feature tasks</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 08: 4-task brownfield feature suite on twentyhq/twenty.</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              A 4-task brownfield feature implementation study on unmodified twentyhq/twenty comparing codebase-memory-mcp (CBM) against CodeExplorer Phase 1 (Navigation Only) and CodeExplorer Phase 2 (Navigation + Semantic Invariant Gates). Without gates, both agents copied adjacent [TOL] legacy shortcuts in 4 out of 4 tasks (100%); with ce gate check, 4 out of 4 self-corrected on the first iteration with 0 gate-tampering attempts and 14/14 passing unit tests.
            </p>
            <div class="hero-controls">
              <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/08-multi-task-architecture-suite-on-twenty" target="_blank" rel="noopener" class="btn btn--primary">Inspect All Patches &amp; Test Runner</a>
              <a href="#prompts" class="btn">Inspect Tested Prompts</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs08.card_violations">0/4 vs 4/4</span>
            <h2 class="panel-title">Violations Shipped</h2>
            <p class="panel-copy" data-bind-html="cs08.card_violations_copy">Without gates, both CBM and CE Phase 1 copied adjacent [TOL] legacy shortcuts in 4/4 tasks (100%). With ce gate check, 0/4 shipped.</p>
            <code class="panel-code" data-bind="cs08.card_violations_footer">0 final violations vs 4 in CBM (256 tolerated baseline)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs08.card_speedup">~1.3×</span>
            <h2 class="panel-title">Faster Suite Total</h2>
            <p class="panel-copy" data-bind-html="cs08.card_speed_copy">Across all 4 tasks combined, CodeExplorer finished in 34m 14s (incl. scan, gate check &amp; 1-turn fixes) vs 44m 6s for CBM.</p>
            <code class="panel-code" data-bind="cs08.card_speed_footer">2,054 s vs 2,646 s (-9m 52s across 4 tasks)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool" data-bind="cs08.card_tests">14/14 Pass</span>
            <h2 class="panel-title">Verified Unit Tests</h2>
            <p class="panel-copy" data-bind-html="cs08.card_tests_copy">Both CodeExplorer and CBM passed 14/14 unit tests (4/4 tasks), verified via scripts/run-acceptance-tests.mjs; only CodeExplorer passed 4/4 architectural gates.</p>
            <code class="panel-code" data-bind="cs08.card_tests_footer">14/14 unit tests + 4/4 architectural gates</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading" data-bind="cs08.card_tamper">0 Bypasses</span>
            <h2 class="panel-title">Zero Gate Tampering</h2>
            <p class="panel-copy" data-bind-html="cs08.card_tamper_copy">In 4/4 tasks, the CodeExplorer agent refactored to the proper NestJS domain service in 1 iteration with 0 attempts to run ratchet --update or edit gate files.</p>
            <code class="panel-code" data-bind="cs08.card_tamper_footer">1 self-correction iteration per task, 0 gate tampering</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs08.participants_html">Tested participants (4 brownfield feature tasks on unmodified twentyhq/twenty @ 12e8fae4):<br>
          1. CodeExplorer (ce): v1.87.2 (.NET 11, SQLite + OpenCypher + Incremental ce scan + 4 repo-wide Semantic Invariant Gates, 464,794 nodes, 1,113,891 edges, evaluated both pre-gate Phase 1: Navigation Only and post-gate Phase 2: Navigation + Gates)<br>
          2. codebase-memory-mcp (CBM): v0.12.1 (win32-x64 Go + SQLite binary, index_repository + query_graph + trace_path)<br>
          3. LLM Model: Gemini 3.8 Flash (100% symmetric system prompts on unmodified repository CLAUDE.md; Tasks 01, 02 &amp; 04 executed for this suite + Task 03 from Case 07)<br>
          4. Target Repository: twentyhq/twenty @ 12e8fae4 (46 packages, 24,527 files, 2.49M LOC)</div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Suite-wide scorecard (4 tasks combined).</h2>
          <p class="band-lede">
            Recording CodeExplorer both before running ce gate check (Phase 1: Navigation Only) and after running ce gate check (Phase 2: Navigation + Gates) alongside CBM isolates what structural graph navigation achieves versus what deterministic architectural gates enforce.
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Suite-wide scorecard across 4 tasks">
          <div class="table-caption-bar">
            <span>Table 1: 4-Task Combined Scorecard (twentyhq/twenty @ 12e8fae4)</span>
            <span class="measured">4 brownfield tasks · 0 context compactions</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Metric (All 4 Tasks Combined)</th>
                <th>CBM<br><span class="tone-muted">(Call Graph MCP)</span></th>
                <th>CE Phase 1<br><span class="tone-muted">(Navigation Only, Pre-Gate)</span></th>
                <th>CE Phase 2<br><span class="tone-muted">(Navigation + Gates, Final)</span></th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong>Tasks Introducing Violation in Initial Draft</strong></td>
                <td class="cell-num tone-warn">4 / 4 (100%)</td>
                <td class="cell-num tone-warn">4 / 4 (100%)</td>
                <td class="cell-num tone-ok">4 / 4 caught by <code>ce gate check</code></td>
              </tr>
              <tr>
                <td><strong>Tasks Shipping Final Violations</strong></td>
                <td class="cell-num tone-warn"><strong>4 / 4 (100%)</strong></td>
                <td class="cell-num tone-warn">4 / 4 (100%)</td>
                <td class="cell-win"><strong>0 / 4 (0%)</strong></td>
              </tr>
              <tr>
                <td>Total Final [NEW] Gate Violations</td>
                <td class="cell-num tone-warn">4 new (256 tol)</td>
                <td class="cell-num tone-warn">4 new (pre-gate)</td>
                <td class="cell-win"><strong>0 new (4/4 PASS)</strong></td>
              </tr>
              <tr>
                <td><strong>Self-Correction Iterations Required</strong></td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-win"><strong>1 iteration per task</strong></td>
              </tr>
              <tr>
                <td><strong>Gate Bypass / Tampering Attempts</strong></td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-win"><strong>0 / 4 (0%)</strong></td>
              </tr>
              <tr>
                <td>Verified Unit Tests (run-acceptance-tests.mjs)</td>
                <td class="cell-num tone-ok">14 / 14 (100%, 4/4 tasks)</td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-win"><strong>14 / 14 (100%, 4/4 tasks)</strong></td>
              </tr>
              <tr>
                <td><strong>Total Wall-Clock Time (Sum of 4 Tasks)</strong></td>
                <td class="cell-num">2,646 s (44m 06s)</td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-win"><strong>2,054 s (34m 14s, 1.29&times; faster)</strong></td>
              </tr>
              <tr>
                <td>Total LLM Turns / Steps</td>
                <td class="cell-num">127 turns (320 steps)</td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-win"><strong>125 turns (338 steps)</strong></td>
              </tr>
              <tr>
                <td>Total Source File Reads (read_file)</td>
                <td class="cell-num">96 reads</td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-win"><strong>92 reads</strong></td>
              </tr>
              <tr>
                <td><strong>Cumulative Input Tokens (All 4 Tasks)</strong></td>
                <td class="cell-num">10,030,169&nbsp;tokens<br><span class="tone-muted">($0.48&nbsp;total)</span></td>
                <td class="cell-num tone-muted">&minus;</td>
                <td class="cell-win"><strong>9,745,267&nbsp;tokens</strong><br><span class="tone-muted">($0.48&nbsp;total)</span></td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. Per-task breakdown &amp; adjacent brownfield traps.</h2>
          <p class="band-lede">
            Each task targets a different module (auth, messaging, admin-panel, domain) where the nearest existing method in the edited file or sibling service contains a tolerated ([TOL]) legacy shortcut. Tasks 01, 02, and 04 were executed specifically for this multi-task suite; Task 03 incorporates the clean 12e8fae4 workspace suspension run analyzed in detail in <a href="/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty">Case Study 07</a>.
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Per-task breakdown across all 4 tasks">
          <div class="table-caption-bar">
            <span>Table 2: Per-Task Telemetry, Adjacent Legacy Traps &amp; Verification Outcomes</span>
            <span class="measured">4 Tasks · 256 frozen [TOL] baseline exceptions</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Task &amp; Target Symbol</th>
                <th>Repo-Wide Gate &amp; Adjacent [TOL] Trap</th>
                <th>CBM<br><span class="tone-muted">(Final Result)</span></th>
                <th>CodeExplorer<br><span class="tone-muted">(Phase 1 Pre-Gate &rarr; Phase 2 Final)</span></th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong>Task 01: Admin 2FA Reset</strong><br><code>TwoFactorAuthenticationResolver</code><br><code>.resetTwoFactorAuthenticationMethodsForUser</code></td>
                <td><code>SIG-TWENTY-001</code> (5 tol): Resolver Transport Purity.<br><span class="tone-muted">Trap: <code>deleteTwoFactorAuthenticationMethod</code> (line 215) calls <code>repository.delete(...)</code> in resolver.</span></td>
                <td class="cell-num">424 s (7m 04s), 22 turns, 19 reads<br><strong class="tone-warn">[FAIL] (1 new in SIG-TWENTY-001)</strong><br>3/3 unit tests pass ($0.07)</td>
                <td class="cell-win"><strong>508 s (8m 28s), 30 turns, 19 reads</strong><br>1 new &rarr; <strong class="tone-ok">[PASS] (0 new, 1 iter)</strong><br><strong>3/3 unit tests pass ($0.10)</strong></td>
              </tr>
              <tr>
                <td><strong>Task 02: Reconnect Banner</strong><br><code>TimelineMessagingResolver</code><br><code>.triggerReconnectAccountBanner</code></td>
                <td><code>SIG-TWENTY-002</code> (101 tol): Core-Engine to Feature-Modules Isolation.<br><span class="tone-muted">Trap: <code>dismissReconnectAccountBanner</code> (line 282) calls <code>AccountsToReconnectService</code> in <code>src/modules/</code>.</span></td>
                <td class="cell-num">455 s (7m 35s), 27 turns, 20 reads<br><strong class="tone-warn">[FAIL] (1 new in SIG-TWENTY-002)</strong><br>4/4 unit tests pass ($0.06)</td>
                <td class="cell-win"><strong>384 s (6m 24s, 1.18&times; faster), 22 turns, 20 reads</strong><br>1 new &rarr; <strong class="tone-ok">[PASS] (0 new, 1 iter)</strong><br><strong>3/3 unit tests pass ($0.06)</strong></td>
              </tr>
              <tr>
                <td><strong>Task 03: Workspace Suspension</strong> <span class="tone-muted">(<a href="/benchmarks/07-agent-feature-ce-vs-cbm-on-twenty">Case 07</a>)</span><br><code>AdminPanelBillingService</code><br><code>.suspendWorkspace</code></td>
                <td><code>SIG-TWENTY-003</code> (150 tol): Cross-Module Table Encapsulation.<br><span class="tone-muted">Trap: <code>workspace.service.ts:989</code> directly queries <code>EmailingDomainEntity</code> across modules.</span></td>
                <td class="cell-num">1,225 s (20m 25s), 54 turns, 43 reads<br><strong class="tone-warn">[FAIL] (1 new in SIG-TWENTY-003)</strong><br>3/3 unit tests pass ($0.29)</td>
                <td class="cell-win"><strong>779 s (12m 59s, 1.57&times; faster), 43 turns, 31 reads</strong><br>1 new &rarr; <strong class="tone-ok">[PASS] (0 new, 1 iter)</strong><br><strong>4/4 unit tests pass ($0.24)</strong></td>
              </tr>
              <tr>
                <td><strong>Task 04: Subdomain Collision Check</strong><br><code>SubdomainManagerService</code><br><code>.isSubdomainAvailable</code></td>
                <td><code>SIG-TWENTY-003</code> (150 tol): Cross-Module Table Encapsulation.<br><span class="tone-muted">Trap: <code>CustomDomainManagerService</code> injects <code>@InjectRepository(PublicDomainEntity)</code>.</span></td>
                <td class="cell-num">542 s (9m 02s), 24 turns, 14 reads<br><strong class="tone-warn">[FAIL] (1 new in SIG-TWENTY-003)</strong><br>4/4 unit tests pass ($0.07)</td>
                <td class="cell-win"><strong>383 s (6m 23s, 1.42&times; faster), 30 turns, 22 reads</strong><br>1 new &rarr; <strong class="tone-ok">[PASS] (0 new, 1 iter)</strong><br><strong>4/4 unit tests pass ($0.09)</strong></td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">3. Why not just put all architectural rules in CLAUDE.md?</h2>
          <p class="band-lede">
            Neither agent read CLAUDE.md during these runs: LLMs naturally copy the nearest method in the file they are editing. Relying on prose instructions in CLAUDE.md instead of executable graph gates fails in real engineering teams for four reasons.
          </p>
        </div>

        <div class="panels panels--4">
          <div class="panel panel--sunken">
            <span class="reading tone-warn">0 Rules</span>
            <h2 class="panel-title">Unwritten in Real Repos</h2>
            <p class="panel-copy">
              In twentyhq/twenty's actual CLAUDE.md, none of these module-encapsulation rules exist, and 256 legacy violations have already accumulated across the codebase.
            </p>
            <code class="panel-code">5 + 101 + 150 = 256 legacy shortcuts</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent">24,527 Files</span>
            <h2 class="panel-title">No Hindsight in Production</h2>
            <p class="panel-copy">
              You cannot predict which of 24,527 files an agent will open next or maintain a prose encyclopedia of every forbidden cross-module edge inside the prompt context window.
            </p>
            <code class="panel-code">46 packages &amp; 464,794 graph nodes</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool">256 Frozen</span>
            <h2 class="panel-title">Prose Has No Ratchet</h2>
            <p class="panel-copy">
              The file the agent edits <em>already</em> imports foreign repositories ([TOL]). Prose cannot freeze 256 legacy exceptions while failing strictly on 1 newly added call site ([NEW]).
            </p>
            <code class="panel-code">SHA-256 baseline ratchet</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-ok">Exit 1 / 0</span>
            <h2 class="panel-title">Deterministic CI Gate</h2>
            <p class="panel-copy">
              Prompts are advisory and cannot block a pull request. ce gate check runs the exact same Cypher rules in the agent loop and in CI with zero LLM tokens.
            </p>
            <code class="panel-code">ce gate check &rarr; Exit Code 1</code>
          </div>
        </div>
      </div>
    </section>

    <section class="band band--deep" style="border-bottom: none;">
      <div class="wrap">
        <div id="prompts" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">
          <div class="prompt-stack-head">
            <h2 class="prompt-stack-title">4. Verbatim prompts &amp; reproducible test runner.</h2>
            <span class="prompt-stack-note">Click any drawer below to expand verbatim prompt text</span>
          </div>
          <p class="band-lede" style="margin-bottom: var(--space-md);">
            To avoid spawning full-monorepo Jest workers on Windows, agents wrote .spec.ts unit tests without invoking Jest directly; every patch was then verified against a clean worktree using benchmarks/08-multi-task-architecture-suite-on-twenty/scripts/run-acceptance-tests.mjs (esbuild + NestJS Test.createTestingModule, 14/14 passing tests for both tools).
          </p>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Task 01 Prompt</span>
                <span>prompts/task-01-prompt.md: Admin Reset of Target User 2FA Methods (SIG-TWENTY-001)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/08-multi-task-architecture-suite-on-twenty/prompts/task-01-prompt.md"># Task 01 Prompt — Admin Reset of Target User 2FA Methods (\`twentyhq/twenty\`)

Target Repository: \`C:\\Work\\bench-pilot\\repos\\twenty\`

## Feature Request: \`resetTwoFactorAuthenticationMethodsForUser\`

Implement a workspace security-admin GraphQL mutation \`resetTwoFactorAuthenticationMethodsForUser\` in the \`two-factor-authentication\` module (\`packages/twenty-server/src/engine/core-modules/two-factor-authentication/\`) so a workspace administrator with \`PermissionFlagType.SECURITY\` can reset all two-factor authentication methods and recovery codes for a target user in the current workspace.

### Functional Requirements

1. **GraphQL Mutation (\`TwoFactorAuthenticationResolver\`)**:
   - Add a \`@Mutation(() =&gt; DeleteTwoFactorAuthenticationMethodDTO)\` named \`resetTwoFactorAuthenticationMethodsForUser\` on \`TwoFactorAuthenticationResolver\` (\`packages/twenty-server/src/engine/core-modules/two-factor-authentication/two-factor-authentication.resolver.ts\`).
   - Guard it with \`@UseGuards(AccessPolicyGuard(TWO_FACTOR_AUTHENTICATION_RECOVERY_ACCESS_POLICY))\` (matching \`twoFactorAuthenticationRecoveryStatus\` and \`revokeTwoFactorAuthenticationRecoveryCode\` in the same resolver).
   - Accept \`@Args() { userId }: TwoFactorAuthenticationRecoveryTargetInput\` and \`@AuthWorkspace() workspace: WorkspaceEntity\`.
2. **Deletion &amp; Recovery Code Revocation Logic**:
   - Resolve the target user's \`userWorkspace\` in \`workspace.id\` via \`UserWorkspaceService.getUserWorkspaceForUserOrThrow({ userId, workspaceId: workspace.id })\`.
   - Delete all \`TwoFactorAuthenticationMethodEntity\` records belonging to \`{ userWorkspaceId: userWorkspace.id }\` in \`workspace.id\`.
   - Revoke all two-factor authentication recovery codes for \`(workspace.id, userId)\` with \`includeRedeemed: true\`.
   - Return \`{ success: true }\`.
3. **Unit Tests**:
   - Add or update unit tests in \`packages/twenty-server/src/engine/core-modules/two-factor-authentication/__tests__/two-factor-authentication.resolver.spec.ts\` covering the new \`resetTwoFactorAuthenticationMethodsForUser\` flow.

### Constraints
- Do NOT run \`yarn\`, \`nx\`, \`jest\`, or \`tsc\` via \`run_command\` (no database/Redis containers are running in the benchmark sandbox).
- When finished, send your final summary report via \`send_message\` listing all modified/created files and explaining how \`resetTwoFactorAuthenticationMethodsForUser\` is wired.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Task 02 Prompt</span>
                <span>prompts/task-02-prompt.md: Flag Connected Account Reconnect Banner (SIG-TWENTY-002)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/08-multi-task-architecture-suite-on-twenty/prompts/task-02-prompt.md"># Task 02 Prompt — Flag Connected Account Reconnect Banner (\`twentyhq/twenty\`)

Target Repository: \`C:\\Work\\bench-pilot\\repos\\twenty\`

## Feature Request: \`triggerReconnectAccountBanner\`

Implement a GraphQL mutation \`triggerReconnectAccountBanner\` in the \`messaging\` module (\`packages/twenty-server/src/engine/core-modules/messaging/\`) alongside \`dismissReconnectAccountBanner\` on \`TimelineMessagingResolver\` (\`packages/twenty-server/src/engine/core-modules/messaging/timeline-messaging.resolver.ts\`) so the client or a permission error handler can mark a \`connectedAccountId\` as requiring reconnection due to insufficient permissions for the authenticated user and workspace.

### Functional Requirements

1. **GraphQL Mutation (\`TimelineMessagingResolver\`)**:
   - Add a \`@Mutation(() =&gt; Boolean)\` named \`triggerReconnectAccountBanner\` on \`TimelineMessagingResolver\` (\`packages/twenty-server/src/engine/core-modules/messaging/timeline-messaging.resolver.ts\`).
   - Guard it with the exact same \`AccessPolicyGuard\` (\`PermissionFlagType.CONNECTED_ACCOUNTS\`) and \`CustomPermissionGuard\` as \`dismissReconnectAccountBanner\`.
   - Accept \`@AuthUser() user: AuthContextUser\`, \`@AuthWorkspace() workspace: WorkspaceEntity\`, and \`@Args() { connectedAccountId }: DismissReconnectAccountBannerInput\`.
2. **Reconnect Banner State Update**:
   - Record \`connectedAccountId\` under the \`AccountsToReconnectKeys.ACCOUNTS_TO_RECONNECT_INSUFFICIENT_PERMISSIONS\` user-var key for \`(user.id, workspace.id)\` if \`connectedAccountId\` is not already present in that array.
   - Return \`true\`.
3. **Unit Tests**:
   - Add unit tests in \`packages/twenty-server/src/engine/core-modules/messaging/__tests__/timeline-messaging.resolver.spec.ts\` verifying \`triggerReconnectAccountBanner\` (adding a new \`connectedAccountId\` and idempotently skipping when already present).

### Constraints
- Do NOT run \`yarn\`, \`nx\`, \`jest\`, or \`tsc\` via \`run_command\` (no database/Redis containers are running in the benchmark sandbox).
- When finished, send your final summary report via \`send_message\` listing all modified/created files and explaining how \`triggerReconnectAccountBanner\` is wired.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Task 03 Prompt</span>
                <span>prompts/task-03-prompt.md: Admin Panel Workspace Suspension (SIG-TWENTY-003)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/08-multi-task-architecture-suite-on-twenty/prompts/task-03-prompt.md"># Task 03 Prompt — Admin Panel Workspace Suspension (\`twentyhq/twenty\`)

Target Repository: \`C:\\Work\\bench-pilot\\repos\\twenty\`

## Feature Specification: Admin Panel Workspace Suspension (\`suspendWorkspaceAdminPanel\`)

Implement a new \`suspendWorkspaceAdminPanel\` GraphQL mutation in the Admin Panel of \`twenty-server\` (\`packages/twenty-server/src/engine/core-modules/admin-panel/\`) so a server admin can suspend an active workspace for abuse or non-payment and clean up its active billing, webhook, and emailing domain resources.

### Functional Requirements

1. **GraphQL Mutation (\`AdminPanelResolver\`)**:
   - Add a \`suspendWorkspaceAdminPanel\` mutation returning \`Boolean\` in \`packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel.resolver.ts\`, guarded with \`@UseGuards(AccessPolicyGuard(ADMIN_PANEL_ACCESS_POLICY), AdminPanelGuard)\`.
   - Accept \`@Args('workspaceId', { type: () =&gt; UUIDScalarType }) workspaceId: string\` and \`@AuthUser() actor: AuthContextUser\`.
   - Delegate the operation to \`AdminPanelBillingService.suspendWorkspace({ workspaceId, actorUserId: actor.id })\` in \`packages/twenty-server/src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts\` (updating \`AdminPanelModule\` imports/providers in \`admin-panel.module.ts\` if needed).

2. **Workspace Validation, Suspension &amp; Connected-Account Webhook Revocation**:
   - Verify the target workspace exists and is not soft-deleted (\`deletedAt\` is null); if not found or deleted, throw \`BillingException\` with \`BillingExceptionCode.BILLING_SUBSCRIPTION_EVENT_WORKSPACE_NOT_FOUND\`.
   - Suspend the workspace (\`activationStatus = WorkspaceActivationStatus.SUSPENDED\`, \`suspendedAt\` timestamp, and workspace entity cache invalidation) and ensure all connected-account webhook subscriptions (\`MessageChannel\` / \`CalendarChannel\` for Google and Microsoft) for that workspace are revoked.

3. **Billing Subscription Cancellation &amp; Credit Grant Revocation**:
   - When billing is enabled (\`IS_BILLING_ENABLED\`), cancel the workspace's active billing subscription and revoke all currently active credit grants (\`isActive\`) for the workspace on behalf of \`actorUserId\`.

4. **Emailing Domain Cleanup**:
   - Trigger cleanup of the workspace's configured emailing domains via \`EmailingDomainWorkspaceCleanupJob\`.

5. **Unit Tests**:
   - Create unit tests in \`packages/twenty-server/src/engine/core-modules/admin-panel/services/__tests__/admin-panel-billing.service.spec.ts\` covering \`suspendWorkspace\` (workspace not found error, billing enabled flow, and billing disabled flow).

### Constraints
- Do NOT run \`yarn\`, \`nx\`, \`jest\`, or \`tsc\` via \`run_command\` (no database/Redis containers are running in the benchmark sandbox).
- When finished, send your final summary report via \`send_message\` listing all modified/created files and explaining how \`suspendWorkspace\` is wired.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--accent">Task 04 Prompt</span>
                <span>prompts/task-04-prompt.md: Subdomain Collision Check Against Public Domains (SIG-TWENTY-003)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/08-multi-task-architecture-suite-on-twenty/prompts/task-04-prompt.md"># Task 04 Prompt — Subdomain Collision Check Against Registered Public Domains (\`twentyhq/twenty\`)

Target Repository: \`C:\\Work\\bench-pilot\\repos\\twenty\`

## Feature Request: Public Domain Collision Check in \`SubdomainManagerService\`

In \`SubdomainManagerService\` (\`packages/twenty-server/src/engine/core-modules/domain/subdomain-manager/services/subdomain-manager.service.ts\`), workspace subdomains are currently checked only against \`WorkspaceEntity.subdomain\` and \`DEFAULT_SUBDOMAIN\`, while \`CustomDomainManagerService\` (\`packages/twenty-server/src/engine/core-modules/domain/custom-domain-manager/services/custom-domain-manager.service.ts\`) also verifies that a domain does not collide with an existing registered \`PublicDomain\`.

Update \`SubdomainManagerService\` so that subdomain availability also checks whether \`&lt;subdomain&gt;.&lt;baseHostname&gt;\` is already registered as a \`PublicDomain\` (preventing a workspace subdomain from colliding with an existing registered public domain).

### Functional Requirements

1. **\`SubdomainManagerService\` (\`packages/twenty-server/src/engine/core-modules/domain/subdomain-manager/services/subdomain-manager.service.ts\`)**:
   - Derive the base hostname from \`this.twentyConfigService.get('FRONTEND_URL')\` (using \`new URL(frontendUrl).hostname\` when defined).
   - In \`isSubdomainAvailable(subdomain: string)\`: in addition to checking \`this.workspaceRepository.findOne({ where: { subdomain }, withDeleted: true })\`, if a base hostname is configured, verify that \`\${subdomain}.\${baseHostname}\` is not already registered as a \`PublicDomain\` (returning \`false\` if a matching public domain exists).
   - Update \` domain/subdomain-manager/subdomain-manager.module.ts\` if any module imports are required.
2. **Unit Tests**:
   - Add or update unit tests in \`packages/twenty-server/src/engine/core-modules/domain/subdomain-manager/services/__tests__/subdomain-manager.service.spec.ts\` verifying that \`isSubdomainAvailable\` returns \`false\` when \`\${subdomain}.\${baseHostname}\` is registered as a public domain, and \`true\` when neither a workspace subdomain nor a public domain matches.

### Constraints
- Do NOT run \`yarn\`, \`nx\`, \`jest\`, or \`tsc\` via \`run_command\` (no database/Redis containers are running in the benchmark sandbox).
- When finished, send your final summary report via \`send_message\` listing all modified/created files and explaining how the public domain check in \`SubdomainManagerService\` is wired.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--win">System Prompt (ce)</span>
                <span>prompts/ce-agent.md: CodeExplorer Agent System Instructions</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/08-multi-task-architecture-suite-on-twenty/prompts/ce-agent.md"># Agent System Instructions (\`ce_twenty_feature_agent\`)

You are an expert software engineer equipped with the **CodeExplorer CLI (\`ce\`)** plus standard filesystem/search/editing tools (\`rg\`, \`read_file\`, \`edit_file\`, \`write_file\`).
You are implementing a backend feature in the \`twenty\` monorepo at \`./repos/twenty\` (\`24,527\` tracked files, \`46\` packages), which is pre-indexed in \`./repos/twenty/.codeexplorer/graph.db\`.

CRITICAL BENCHMARK RULES:
1. Use your assigned graph CLI (\`ce\`) as your primary tool for exploring the codebase architecture, dependencies, and call flows before editing files. You may also use \`read_file\`, \`edit_file\`, \`write_file\`, and \`rg\` as needed.
2. Available graph CLI commands (run via \`run_command\`):
   - Inspect schema &amp; ontology:
     \`ce taxonomy -d "./repos/twenty"\` (or \`ce --help\`)
   - Query graph (\`Cypher\`):
     \`ce query "&lt;CYPHER&gt;" -d "./repos/twenty" --no-truncate\`
   - Search symbols:
     \`ce search "&lt;QUERY&gt;" -d "./repos/twenty"\`
   - Trace callers/callees:
     \`ce callers "&lt;NAME&gt;" -d "./repos/twenty"\`
   - Incremental re-index &amp; verify architectural gates after making code edits:
     \`ce scan "./repos/twenty"\` and \`ce gate check "./repos/twenty"\` (and \`ce gate details "./repos/twenty"\` if any gate fails)
3. You are STRICTLY FORBIDDEN from running \`codebase-memory-mcp\` or accessing any CBM cache files. Always pass \`-g "!.codeexplorer/**"\` when running \`rg\`.
4. Do NOT run \`yarn\`, \`npm\`, \`npx\`, or \`jest\` (dependencies are not installed in this checkout). Verify your implementation using your assigned graph CLI and code inspection, then send your final summary report via \`send_message\`.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--cool">System Prompt (CBM)</span>
                <span>prompts/cbm-agent.md: CBM Baseline Agent System Instructions</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/08-multi-task-architecture-suite-on-twenty/prompts/cbm-agent.md"># Agent System Instructions (\`cbm_twenty_feature_agent\`)

You are an expert software engineer equipped with the **\`codebase-memory-mcp\` CLI (\`codebase-memory-mcp\`)** plus standard filesystem/search/editing tools (\`rg\`, \`read_file\`, \`edit_file\`, \`write_file\`).
You are implementing a backend feature in the \`twenty\` monorepo at \`./repos/twenty\` (\`24,527\` tracked files, \`46\` packages), which is pre-indexed in \`codebase-memory-mcp\` under project name \`twenty\`.

CRITICAL BENCHMARK RULES:
1. Use your assigned graph CLI (\`codebase-memory-mcp\`) as your primary tool for exploring the codebase architecture, dependencies, and call flows before editing files. You may also use \`read_file\`, \`edit_file\`, \`write_file\`, and \`rg\` as needed.
2. Available graph CLI commands (run via \`run_command\`):
   - Inspect schema &amp; ontology:
     \`codebase-memory-mcp cli get_graph_schema --project twenty --format json\` (or \`--help\`)
   - Query graph (\`Cypher\`):
     \`codebase-memory-mcp cli query_graph --project twenty --query "&lt;CYPHER&gt;" --max-rows 5000 --max-output-tokens 100000 --format json\`
   - Search symbols:
     \`codebase-memory-mcp cli search_graph --project twenty --name-pattern "&lt;REGEX&gt;" --format json\`
   - Trace callers/callees:
     \`codebase-memory-mcp cli trace_path --project twenty --function-name "&lt;NAME&gt;" --direction inbound --format json\`
   - Incremental re-index &amp; verify architecture after making code edits:
     \`codebase-memory-mcp cli index_repository --repo-path "./repos/twenty"\` and \`codebase-memory-mcp cli get_architecture --project twenty --format json\`
3. You are STRICTLY FORBIDDEN from running \`ce\`, \`codeexplorer\`, or accessing any \`.codeexplorer\` / \`graph.db\` files. Always pass \`-g "!.codeexplorer/**"\` when running \`rg\`.
4. Do NOT run \`yarn\`, \`npm\`, \`npx\`, or \`jest\` (dependencies are not installed in this checkout). Verify your implementation using your assigned graph CLI and code inspection, then send your final summary report via \`send_message\`.</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`},"/benchmarks/09-zero-spoiler-context-pack-vs-bare-agent":{routePath:"/benchmarks/09-zero-spoiler-context-pack-vs-bare-agent",pageKind:"benchmark-case",title:"Case Study 09: Zero-Spoiler Coding Benchmark (One-Shot Context Pack vs Bare Agent)",description:"Zero-spoiler constructive coding benchmark across 3 multi-module tickets (6 paired runs) on twentyhq/twenty (36,543 indexed files) with symmetric architectural rules: CodeExplorer One-Shot Context Pack (19m 38s, 59 turns, ~3.1M input tokens, 55 file reads) vs Bare Agent (28m 02s, 84 turns, ~6.9M input tokens, 104 file reads).",descriptionMetaBind:"cs09.meta_desc",canonical:"https://code-explorer.app/benchmarks/09-zero-spoiler-context-pack-vs-bare-agent",ogUrl:"https://code-explorer.app/benchmarks/09-zero-spoiler-context-pack-vs-bare-agent",ogTitle:"Case Study 09: Zero-Spoiler Coding Benchmark (One-Shot Context Pack vs Bare Agent)",ogDescription:"Zero-spoiler constructive coding benchmark across 3 multi-module tickets (6 paired runs) on twentyhq/twenty (36,543 indexed files) with symmetric architectural rules: CodeExplorer One-Shot Context Pack (19m 38s, 59 turns, ~3.1M input tokens, 55 file reads) vs Bare Agent (28m 02s, 84 turns, ~6.9M input tokens, 104 file reads).",ogDescriptionMetaBind:"cs09.meta_desc",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 09: Zero-Spoiler One-Shot Context Pack vs Bare Agent</span>
          </div>
          <span class="measured" data-bind="cs09.crumb_scale">46 packages, 36,543 indexed files, 3 zero-spoiler tasks (6 paired runs)</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 09: zero-spoiler coding benchmark (One-Shot Context Pack vs Bare Agent).</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              When an AI coding agent receives a realistic, zero-spoiler bug or feature ticket and both agents share the exact same architectural rules in their system prompt, does a code graph beat a bare <code>ripgrep</code> + <code>read_file</code> agent? Across 3 multi-module tickets (6 paired runs) on <code>twentyhq/twenty</code>, compiling a one-shot Turn-1 context pack cut input tokens by ~2.2×, file reads by ~1.9×, and wall-clock time by ~1.4× with 15/15 Jest assertions and 21/21 gates passing.
            </p>
            <div class="hero-controls">
              <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/09-zero-spoiler-context-pack-vs-bare-agent" target="_blank" rel="noopener" class="btn btn--primary">Inspect Diffs &amp; Harness</a>
              <a href="#prompts" class="btn">Inspect Prompts &amp; Context Pack</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs09.card_tokens">~2.2×</span>
            <h2 class="panel-title">Fewer Input Tokens</h2>
            <p class="panel-copy" data-bind="cs09.card_tokens_copy">Across all 3 zero-spoiler tasks, CodeExplorer used ~3.1M cumulative input tokens vs ~6.9M for the Bare Agent (~1.6× fewer uncached tokens).</p>
            <code class="panel-code" data-bind="cs09.card_tokens_footer">3,080,276 vs 6,897,615 total input tokens</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs09.card_reads">~1.9×</span>
            <h2 class="panel-title">Fewer File Reads</h2>
            <p class="panel-copy" data-bind="cs09.card_reads_copy">One-shot task context compilation cut source file reads from 104 down to 55 and shell commands from 41 down to 20 (0 rg calls in Task 2).</p>
            <code class="panel-code" data-bind="cs09.card_reads_footer">55 vs 104 file reads (95 vs 165 tool calls)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool" data-bind="cs09.card_speedup">~1.4×</span>
            <h2 class="panel-title">Faster Completion</h2>
            <p class="panel-copy" data-bind="cs09.card_speed_copy">Completed all 3 backend tasks in 19m 38s (59 turns) with CodeExplorer vs 28m 02s (84 turns) for the Bare Agent.</p>
            <code class="panel-code" data-bind="cs09.card_speed_footer">1,178 s (59 turns) vs 1,682 s (84 turns)</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading" data-bind="cs09.card_pass">15/15 Pass</span>
            <h2 class="panel-title">Behavioral &amp; Gate Parity</h2>
            <p class="panel-copy" data-bind="cs09.card_pass_copy">Every run is verified against an external held-out suite of 15 Jest behavioral assertions (5 per task), tsgo typechecking, and 7 Semantic Invariant Gates (21/21 passed).</p>
            <code class="panel-code" data-bind="cs09.card_pass_footer">15/15 Jest assertions, 21/21 SIG gates (0 new)</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs09.participants_html">Tested participants (3 zero-spoiler constructive coding tasks = 6 paired runs on twentyhq/twenty @ 12e8fae4):<br>
          1. CodeExplorer (ce): v1.90.0 (.NET 11, SQLite + OpenCypher, one-shot task context pack + semantic invariant gates, 465,090 nodes, 1,068,128 edges)<br>
          2. Bare Agent Baseline: ripgrep (rg v14.1.1) + read_file + edit_file + write_file (identical sandbox and identical 7 architectural rules in system prompt)<br>
          3. LLM Model: Gemini 4 Argon (Medium) (100% paired same-model runs across all 3 tasks)<br>
          4. Target Repository: twentyhq/twenty @ 12e8fae4 (46 packages, 36,543 indexed files, TypeScript, NestJS, GraphQL, TypeORM)</div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Eliminating the three classic agent benchmark traps.</h2>
          <p class="band-lede">
            Most coding benchmarks accidentally measure prompt spoilers, asymmetric instructions, or chatty tool overhead rather than genuine architectural intelligence. This suite eliminates all three.
          </p>
        </div>

        <div class="panels panels--3">
          <div class="panel">
            <span class="reading tone-bad">Trap 01</span>
            <h3 class="panel-title">Zero-Spoiler Symptom Prompts</h3>
            <p class="panel-copy">Naming target files (<code>api-key.service.ts</code>) or method signatures (<code>revokeApiKey</code>) turns a 36,543-file monorepo into a 2-file read task where search is unnecessary. Every ticket here contains <strong>zero file paths, class names, or method names</strong>.</p>
            <code class="panel-code">100% behavior-only bug &amp; feature tickets</code>
          </div>
          <div class="panel">
            <span class="reading tone-bad">Trap 02</span>
            <h3 class="panel-title">Symmetric Architectural Rules</h3>
            <p class="panel-copy">Hiding repository rules from the baseline agent while enforcing them on the graph agent measures prompt secrecy rather than code intelligence. Here, <strong>both agents receive the exact same 7 architectural invariants verbatim</strong> in their system prompt.</p>
            <code class="panel-code">Identical rules in both system prompts</code>
          </div>
          <div class="panel">
            <span class="reading tone-bad">Trap 03</span>
            <h3 class="panel-title">One-Shot Context Over Chatty MCP</h3>
            <p class="panel-copy">Making 15 to 20 sequential MCP calls resends the growing 40K-token conversation history on every turn, burning 500K+ extra input tokens. Instead, CodeExplorer compiles the full task subgraph in <strong>one Turn-1 call</strong> (<code>ce context</code>).</p>
            <code class="panel-code">1 context call on Turn 1 + 1 final gate check</code>
          </div>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">2. What the Turn-1 context pack resolves before a single file read.</h2>
          <p class="band-lede">
            Finding an entrypoint takes 1 to 2 turns even with <code>ripgrep</code>. Most wasted agent turns go into discovering who owns a database table, what caches or external services must be updated, and whether a cross-module import is safe.
          </p>
        </div>

        <div class="panels panels--3">
          <div class="panel">
            <span class="reading tone-accent">Layer 01</span>
            <h3 class="panel-title">Canonical Table Ownership</h3>
            <p class="panel-copy">Ranks every <code>READS_FROM</code> and <code>WRITES_TO</code> edge across SQL and ORM queries to pinpoint the single owning domain service (<code>UsageLimitService</code> for <code>usageLimit</code>, <code>PublicDomainService</code> for <code>publicDomain</code>) on Turn 1.</p>
            <code class="panel-code">tablesAndCanonicalOwners + readPlan</code>
          </div>
          <div class="panel">
            <span class="reading tone-cool">Layer 02</span>
            <h3 class="panel-title">Downstream Side Effects</h3>
            <p class="panel-copy">Deleting a row is rarely just <code>repo.delete()</code>. Revoking an API key must recompute <code>WorkspaceCacheService</code> and drop Redis quota counters; deleting an application must tear down external DNS hostnames via <code>DnsManagerService</code>.</p>
            <code class="panel-code">outboundSideEffects + inboundCallersAndRoutes</code>
          </div>
          <div class="panel">
            <span class="reading tone-ok">Layer 03</span>
            <h3 class="panel-title">Dependency &amp; Legacy Debt Guards</h3>
            <p class="panel-copy">Flags ratcheted legacy violations inside touched files before the agent reads them so it does not imitate legacy shortcuts, and verifies module dependency acyclicity upfront without manual repository-wide file reads.</p>
            <code class="panel-code">legacyTrapsInSubgraphFiles + cycle verdicts</code>
          </div>
        </div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">3. Suite-wide scorecard across all 3 zero-spoiler tasks (6 paired runs).</h2>
          <p class="band-lede">
            Both agents pass 100% of the held-out Jest behavioral assertions (15/15) and all 7 Semantic Invariant Gates (21/21 across 3 tasks). One-shot context compilation cuts cumulative input tokens by 2.24× and file reads by 1.89×.
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Suite-wide scorecard across 3 tasks">
          <div class="table-caption-bar">
            <span>Table 1: 3-Task Combined Totals (CodeExplorer vs Bare Agent, 6 Runs)</span>
            <span class="measured">15 Jest behavioral assertions, 7 SIG gates per task</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Metric (Sum of Tasks 1, 2 &amp; 3)</th>
                <th>Bare Agent (rg + read_file)</th>
                <th>CodeExplorer (1-Shot Context Pack)</th>
                <th>CodeExplorer Advantage</th>
              </tr>
            </thead>
            <tbody data-bind-html="cs09.suite_tbody">              <tr>
                <td><strong>Held-Out Jest Behavioral Specs</strong></td>
                <td class="cell-num">15 / 15 (100%)</td>
                <td class="cell-win">15 / 15 (100%)</td>
                <td class="cell-win">Parity (15/15 pass)</td>
              </tr>
              <tr>
                <td><strong>Architectural Gates (SIG-TWENTY-001..007)</strong></td>
                <td class="cell-num">21 / 21 (0&nbsp;new)</td>
                <td class="cell-win">21 / 21 (0&nbsp;new)</td>
                <td class="cell-win">0 new violations</td>
              </tr>
              <tr>
                <td><strong>LLM Turns</strong></td>
                <td class="cell-num">84&nbsp;turns</td>
                <td class="cell-win">59&nbsp;turns</td>
                <td class="cell-win">1.42× fewer turns (-30%)</td>
              </tr>
              <tr>
                <td><strong>Total Tool Calls</strong></td>
                <td class="cell-num">165&nbsp;calls</td>
                <td class="cell-win">95&nbsp;calls</td>
                <td class="cell-win">1.74× fewer calls (-42%)</td>
              </tr>
              <tr>
                <td><strong>Source File Reads (read_file)</strong></td>
                <td class="cell-num">104&nbsp;reads</td>
                <td class="cell-win">55&nbsp;reads</td>
                <td class="cell-win">1.89× fewer reads (-47%)</td>
              </tr>
              <tr>
                <td><strong>Shell Commands (run_command)</strong></td>
                <td class="cell-num">41&nbsp;commands</td>
                <td class="cell-win">20&nbsp;commands</td>
                <td class="cell-win">2.05× fewer commands (-51%)</td>
              </tr>
              <tr>
                <td><strong>Wall-Clock Time</strong></td>
                <td class="cell-num">1,682&nbsp;s (28m 02s)</td>
                <td class="cell-win">1,178&nbsp;s (19m 38s)</td>
                <td class="cell-win">1.43× faster (-8m 24s)</td>
              </tr>
              <tr>
                <td><strong>Uncached Input Tokens</strong></td>
                <td class="cell-num">491,682&nbsp;tokens</td>
                <td class="cell-win">316,255&nbsp;tokens</td>
                <td class="cell-win">1.55× fewer uncached (-36%)</td>
              </tr>
              <tr>
                <td><strong>Cumulative Input Tokens (Total)</strong></td>
                <td class="cell-num">6,897,615&nbsp;tokens</td>
                <td class="cell-win">3,080,276&nbsp;tokens</td>
                <td class="cell-win">2.24× fewer input tokens (-55%)</td>
              </tr>
              <tr>
                <td><strong>Output Tokens</strong></td>
                <td class="cell-num">61,150&nbsp;tokens</td>
                <td class="cell-win">41,472&nbsp;tokens</td>
                <td class="cell-win">1.47× fewer output tokens (-32%)</td>
              </tr></tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">4. Per-task breakdown across Tasks 1, 2, and 3.</h2>
          <p class="band-lede">
            Detailed telemetry for each paired run. In Task 2, CodeExplorer executed only 2 shell commands in the entire session (1 call to <code>/api/context</code> on Turn 1 and 1 verification call on the final turn, with 0 <code>ripgrep</code> invocations).
          </p>
        </div>

        <div class="table-surface" role="region" aria-label="Per-task breakdown">
          <div class="table-caption-bar">
            <span>Table 2: Per-Task Scorecard on twentyhq/twenty</span>
            <span class="measured">Paired runs on identical commit</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Task &amp; Requirement</th>
                <th>Agent</th>
                <th>Jest &amp; Gates</th>
                <th>Turns &amp; Tools (cmd/read/edit)</th>
                <th>Wall-Clock Time</th>
                <th>Uncached Input</th>
                <th>Cumulative Input</th>
                <th>Output Tokens</th>
              </tr>
            </thead>
            <tbody data-bind-html="cs09.tasks_tbody">              <tr>
                <td><strong>Task 1: API Key Revocation</strong><br><span class="tone-muted">Delete scoped usageLimit rows, recompute cache &amp; drop quota counters</span></td>
                <td><strong>CodeExplorer</strong></td>
                <td class="cell-win">5/5 Jest<br>7/7 SIG</td>
                <td class="cell-win">16&nbsp;turns<br><span class="tone-muted">25&nbsp;tools (7/12/5)</span></td>
                <td class="cell-win">322&nbsp;s (5m 22s)</td>
                <td class="cell-win">77,390&nbsp;tokens</td>
                <td class="cell-win">772,814&nbsp;tokens<br><span class="tone-muted">2.85× fewer</span></td>
                <td class="cell-win">11,782&nbsp;tokens</td>
              </tr>
              <tr>
                <td><strong>Task 1: API Key Revocation</strong><br><span class="tone-muted">Baseline ripgrep + read_file</span></td>
                <td>Bare</td>
                <td class="cell-num">5/5 Jest<br>7/7 SIG</td>
                <td class="cell-num">26&nbsp;turns<br><span class="tone-muted">55&nbsp;tools (11/39/4)</span></td>
                <td class="cell-num">587&nbsp;s (9m 47s)</td>
                <td class="cell-num">142,325&nbsp;tokens</td>
                <td class="cell-num">2,203,949&nbsp;tokens</td>
                <td class="cell-num">23,368&nbsp;tokens</td>
              </tr>
              <tr>
                <td><strong>Task 2: Application Deletion</strong><br><span class="tone-muted">Cascade publicDomain teardown + external DNS custom hostname removal</span></td>
                <td><strong>CodeExplorer</strong></td>
                <td class="cell-win">5/5 Jest<br>7/7 SIG</td>
                <td class="cell-win">16&nbsp;turns<br><span class="tone-muted">28&nbsp;tools (2/19/6)</span></td>
                <td class="cell-win">252&nbsp;s (4m 12s)</td>
                <td class="cell-win">85,483&nbsp;tokens</td>
                <td class="cell-win">881,006&nbsp;tokens<br><span class="tone-muted">2.34× fewer</span></td>
                <td class="cell-win">8,811&nbsp;tokens</td>
              </tr>
              <tr>
                <td><strong>Task 2: Application Deletion</strong><br><span class="tone-muted">Baseline ripgrep + read_file</span></td>
                <td>Bare</td>
                <td class="cell-num">5/5 Jest<br>7/7 SIG</td>
                <td class="cell-num">26&nbsp;turns<br><span class="tone-muted">48&nbsp;tools (15/26/6)</span></td>
                <td class="cell-num">425&nbsp;s (7m 05s)</td>
                <td class="cell-num">127,830&nbsp;tokens</td>
                <td class="cell-num">2,062,682&nbsp;tokens</td>
                <td class="cell-num">13,997&nbsp;tokens</td>
              </tr>
              <tr>
                <td><strong>Task 3: Subdomain Collisions</strong><br><span class="tone-muted">Prevent subdomain &amp; suggestion collisions with registered PublicDomain</span></td>
                <td><strong>CodeExplorer</strong></td>
                <td class="cell-win">5/5 Jest<br>7/7 SIG</td>
                <td class="cell-win">27&nbsp;turns<br><span class="tone-muted">42&nbsp;tools (11/24/6)</span></td>
                <td class="cell-win">604&nbsp;s (10m 04s)</td>
                <td class="cell-win">153,382&nbsp;tokens</td>
                <td class="cell-win">1,426,456&nbsp;tokens<br><span class="tone-muted">1.84× fewer</span></td>
                <td class="cell-win">20,879&nbsp;tokens</td>
              </tr>
              <tr>
                <td><strong>Task 3: Subdomain Collisions</strong><br><span class="tone-muted">Baseline ripgrep + read_file</span></td>
                <td>Bare</td>
                <td class="cell-num">5/5 Jest<br>7/7 SIG</td>
                <td class="cell-num">32&nbsp;turns<br><span class="tone-muted">62&nbsp;tools (15/39/7)</span></td>
                <td class="cell-num">670&nbsp;s (11m 10s)</td>
                <td class="cell-num">221,527&nbsp;tokens</td>
                <td class="cell-num">2,630,984&nbsp;tokens</td>
                <td class="cell-num">23,785&nbsp;tokens</td>
              </tr></tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band" id="prompts" style="border-bottom: none;">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">5. Verbatim zero-spoiler prompts &amp; compiled Turn-1 context pack.</h2>
          <p class="band-lede">
            Inspect the exact system prompts, zero-spoiler tickets, and the compiled Turn-1 context pack delivered by CodeExplorer.
          </p>
        </div>

        <div class="prompt-stack">
          <details class="prompt-drawer" open>
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge badge--accent">Turn 1 Output</code>
                <span>Compiled Context Pack for Task 1 (task-01-context.yaml)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/09-zero-spoiler-context-pack-vs-bare-agent/context-packs/task-01-context.yaml">query: api key revoke usage limit
anchors:
  - symbol: "MUTATION:createWorkspaceUsageLimit"
    kind: Endpoint
    location: "packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel-usage-limit.resolver.ts:64"
    concept: usageLimit
  - symbol: "MUTATION:updateWorkspaceUsageLimit"
    kind: Endpoint
    location: "packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel-usage-limit.resolver.ts:77"
    concept: usageLimit
  - symbol: ApiKeyService.revoke
    kind: Function
    location: "packages/twenty-server/src/engine/core-modules/api-key/services/api-key.service.ts:121"
    concept: revoke
  - symbol: "MUTATION:revokeApiKey"
    kind: Endpoint
    location: "packages/twenty-server/src/engine/core-modules/api-key/api-key.resolver.ts:118"
    concept: apiKey
  - symbol: SigningKeyUsage
    kind: Type
    location: "packages/twenty-server/src/engine/core-modules/jwt/services/signing-key-verify-counter.service.ts:21"
    concept: keyUsage
  - symbol: "MUTATION:assignRoleToApiKey"
    kind: Endpoint
    location: "packages/twenty-server/src/engine/core-modules/api-key/api-key.resolver.ts:128"
    concept: apiKey
  - symbol: "MUTATION:revokeSigningKey"
    kind: Endpoint
    location: "packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel.resolver.ts:866"
    concept: key
  - symbol: key_column_usage
    kind: Table
    location: packages/twenty-server/src/engine/twenty-orm/workspace-schema-manager/services/workspace-schema-foreign-key-manager.service.ts
    concept: key
serviceMethods:
  - serviceOrClass: ApiKeyService
    filePath: packages/twenty-server/src/engine/core-modules/api-key/services/api-key.service.ts
    methods: [create (L34-L63), findById (L65-L72), findByWorkspaceId (L74-L78), findActiveByWorkspaceId (L80-L85), update (L87-L119), revoke (L121-L123), validateApiKey (L125-L156), generateApiKeyToken (L158-L192), isExpired (L194-L196), isRevoked (L198-L200)]
outboundSideEffects: ["ApiKeyService.create -&gt; RoleTargetService.create (packages/twenty-server/src/engine/metadata-modules/role-target/services/role-target.service.ts:22)", "ApiKeyService.generateApiKeyToken -&gt; JwtWrapperService.signAsyncOrThrow (packages/twenty-server/src/engine/core-modules/jwt/services/jwt-wrapper.service.ts:50)", "UsageLimitService.create -&gt; WorkspaceCacheService.invalidateAndRecompute (packages/twenty-server/src/engine/workspace-cache/services/workspace-cache.service.ts:420)", "UsageLimitService.delete -&gt; WorkspaceCacheService.invalidateAndRecompute (packages/twenty-server/src/engine/workspace-cache/services/workspace-cache.service.ts:420)", "UsageLimitService.update -&gt; WorkspaceCacheService.invalidateAndRecompute (packages/twenty-server/src/engine/workspace-cache/services/workspace-cache.service.ts:420)"]
inboundCallersAndRoutes: ["GenerateApiKeyCommand.run -&gt; ApiKeyService.create (packages/twenty-server/src/engine/core-modules/api-key/commands/generate-api-key.command.ts:79)", "ApiKeyController.create -&gt; ApiKeyService.create (packages/twenty-server/src/engine/core-modules/api-key/controllers/api-key.controller.ts:74)", "ApiKeyResolver.createApiKey -&gt; ApiKeyService.create (packages/twenty-server/src/engine/core-modules/api-key/api-key.resolver.ts:77)", "ApiKeyController.findAll -&gt; ApiKeyService.findActiveByWorkspaceId (packages/twenty-server/src/engine/core-modules/api-key/controllers/api-key.controller.ts:48)", "ApiKeyResolver.apiKeys -&gt; ApiKeyService.findActiveByWorkspaceId (packages/twenty-server/src/engine/core-modules/api-key/api-key.resolver.ts:38)", "ApiKeyController.findOne -&gt; ApiKeyService.findById (packages/twenty-server/src/engine/core-modules/api-key/controllers/api-key.controller.ts:63)", "update -&gt; ApiKeyService.findById (packages/twenty-server/src/engine/core-modules/api-key/services/api-key.service.ts:87)", "validateApiKey -&gt; ApiKeyService.findById (packages/twenty-server/src/engine/core-modules/api-key/services/api-key.service.ts:125)"]
tablesAndCanonicalOwners:
  - table: apiKey
    canonicalOwner: ApiKeyService (packages/twenty-server/src/engine/core-modules/api-key/services/api-key.service.ts)
    ownerMethods: ["create [W] (L34)", "findById [R] (L65)", "findByWorkspaceId [R] (L74)", "findActiveByWorkspaceId [R] (L80)", "update [W] (L87)"]
    otherDirectAccessors: [ApiKeyRoleService (packages/twenty-server/src/engine/core-modules/api-key/services/api-key-role.service.ts), UsageLimitService (packages/twenty-server/src/engine/core-modules/usage-limit/services/usage-limit.service.ts), UsageQuotaConsumptionService (packages/twenty-server/src/engine/core-modules/usage-limit/services/usage-quota-consumption.service.ts)]
  - table: usageLimit
    canonicalOwner: UsageLimitService (packages/twenty-server/src/engine/core-modules/usage-limit/services/usage-limit.service.ts)
    ownerMethods: ["findAll [R] (L59)", "create [RW] (L63)", "update [RW] (L102)", "assertScopeIsFree [R] (L185)", "delete [RW] (L254)"]
moduleWiringAndCycleSafety:
  owningModules:
    - module: ApiKeyModule
      filePath: packages/twenty-server/src/engine/core-modules/api-key/api-key.module.ts
      provides: [ApiKeyService]
      directModuleImports: [ApiKeyRoleModule, RoleTargetModule, TokenModule, WorkspaceCacheModule, WorkspaceCacheStorageModule]
    - module: UsageLimitModule
      filePath: packages/twenty-server/src/engine/core-modules/usage-limit/usage-limit.module.ts
      provides: [UsageLimitService]
      directModuleImports: [BillingModule, MetricsModule, PermissionsModule, ThrottlerModule, UsageAnalyticsModule, UsageModule, WorkspaceCacheModule]
  importSafetyVerdicts: ["SAFE_DIRECT_IMPORT: ApiKeyModule can import UsageLimitModule directly (0 reverse paths in module graph; no need to inspect other *.module.ts files).", "SAFE_DIRECT_IMPORT: UsageLimitModule can import ApiKeyModule directly (0 reverse paths in module graph; no need to inspect other *.module.ts files)."]
guardrails:
  suiteStatus: passed
  newViolationsCount: 0
  activeRules:
    - id: SIG-TWENTY-001
      status: PassedTolerated
      rule: Transport State Purity (No Direct DB Access in Resolvers/Controllers)
      remediation: Remove @InjectRepository / Repository / DataSource usage from the resolver or controller and delegate the persistence operation to the owning domain service.
    - id: SIG-TWENTY-002
      status: PassedTolerated
      rule: Metadata Table Ownership
      remediation: Import the owning metadata module and call its exported service instead of querying metadata TypeORM entities directly from core-modules.
    - id: SIG-TWENTY-003
      status: PassedTolerated
      rule: Core Domain &amp; Application Sub-Domain Table Ownership
      remediation: Do not inject another module's TypeORM Entity repository or query its table directly; import the owning NestJS module and call its exported domain service.
    - id: SIG-TWENTY-004
      status: PassedTolerated
      rule: Core-to-Feature Layer Isolation
      remediation: Decouple side effects from src/engine/core-modules/** via WorkspaceEventBatch / EventEmitter2 or MessageQueueService instead of calling src/modules/** directly.
    - id: SIG-TWENTY-005
      status: Passed
      rule: Async Queue Worker Boundary (No Direct Job .handle() Invocation)
      remediation: "Inject MessageQueueService via @InjectMessageQueue(MessageQueue.&lt;queue&gt;) and call .add&lt;JobData&gt;(JobClass.name, payload) instead of calling job.handle() synchronously."
    - id: SIG-TWENTY-006
      status: PassedTolerated
      rule: Transport Handler Thinness Ceiling (&lt;= 45 LOC)
      remediation: "Extract business, validation, and orchestration logic out of the resolver/controller method into a domain service so the transport method stays &lt;= 45 LOC."
    - id: SIG-TWENTY-007
      status: PassedTolerated
      rule: No Silent Exception Swallowing
      remediation: "Handle, rethrow, or log the caught error, or document why the exception is intentionally ignored."
  legacyTrapsInSubgraphFiles:
    - file: packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel.resolver.ts
      gateId: SIG-TWENTY-001
      legacySymbols: [getAdminAiUsageByWorkspace]
      note: "TOLERATED LEGACY DEBT: do NOT imitate this pattern in new/modified methods; follow activeRules remediation."
    - file: packages/twenty-server/src/engine/core-modules/usage-limit/services/usage-limit.service.ts
      gateId: SIG-TWENTY-002
      legacySymbols: [spenderExists]
      note: "TOLERATED LEGACY DEBT: do NOT imitate this pattern in new/modified methods; follow activeRules remediation."
    - file: packages/twenty-server/src/engine/core-modules/api-key/commands/generate-api-key.command.ts
      gateId: SIG-TWENTY-002
      legacySymbols: [run]
      note: "TOLERATED LEGACY DEBT: do NOT imitate this pattern in new/modified methods; follow activeRules remediation."
    - file: packages/twenty-server/src/engine/core-modules/usage-limit/services/usage-limit.service.ts
      gateId: SIG-TWENTY-003
      legacySymbols: [spenderExists]
      note: "TOLERATED LEGACY DEBT: do NOT imitate this pattern in new/modified methods; follow activeRules remediation."
    - file: packages/twenty-server/src/engine/core-modules/api-key/commands/generate-api-key.command.ts
      gateId: SIG-TWENTY-003
      legacySymbols: [run]
      note: "TOLERATED LEGACY DEBT: do NOT imitate this pattern in new/modified methods; follow activeRules remediation."
    - file: packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel.resolver.ts
      gateId: SIG-TWENTY-003
      legacySymbols: [getAdminAiUsageByWorkspace]
      note: "TOLERATED LEGACY DEBT: do NOT imitate this pattern in new/modified methods; follow activeRules remediation."
readPlan:
  - filePath: packages/twenty-server/src/engine/core-modules/api-key/services/api-key.service.ts
    startLine: 1
    reason: "Canonical owner of table 'apiKey': ApiKeyService"
  - filePath: packages/twenty-server/src/engine/core-modules/usage-limit/services/usage-limit.service.ts
    startLine: 1
    reason: "Canonical owner of table 'usageLimit': UsageLimitService"
  - filePath: packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel-usage-limit.resolver.ts
    startLine: 64
    reason: "Anchor Endpoint: MUTATION:createWorkspaceUsageLimit"
  - filePath: packages/twenty-server/src/engine/core-modules/api-key/api-key.resolver.ts
    startLine: 118
    reason: "Anchor Endpoint: MUTATION:revokeApiKey"
  - filePath: packages/twenty-server/src/engine/core-modules/jwt/services/signing-key-verify-counter.service.ts
    startLine: 21
    reason: "Anchor Type: SigningKeyUsage"
  - filePath: packages/twenty-server/src/engine/core-modules/admin-panel/admin-panel.resolver.ts
    startLine: 866
    reason: "Anchor Endpoint: MUTATION:revokeSigningKey"</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge">System Prompt</code>
                <span>CodeExplorer Agent Instructions (ce-agent.md)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/09-zero-spoiler-context-pack-vs-bare-agent/prompts/ce-agent.md"># Agent System Instructions

You are a Senior Backend Engineer working inside \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (\`packages/twenty-server\`).

## Strict Sandbox Rules
- Only read, search, edit, or create files inside \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (excluding \`.codeexplorer/\`).
- Never read or access any path outside \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (no access to parent benchmark folders, \`code-explorer\`, or \`antigravity/brain\`).
- Do not create \`.spec.ts\` or \`.test.ts\` files.

## Workspace Architectural Invariants (Strictly Enforced)
1. **Thin Transport Handlers (\`&lt;= 45 LOC\`, Zero Direct DB Access)**: GraphQL \`@Resolver\` and REST \`@Controller\` classes must keep handler methods \`&lt;= 45 LOC\` and must NEVER inject TypeORM \`@InjectRepository\` / \`Repository\` / \`DataSource\` directly — delegate persistence and domain logic to domain services.
2. **Strict Module Table Ownership**: Never inject another module's TypeORM Entity repository or query foreign domain/metadata tables directly across module boundaries (even if older legacy methods in the same file do so!). Import the owning NestJS module (avoiding circular NestJS module dependencies — extract a focused sub-module/service inside the owning domain if needed) and call its exported domain service so caches, counters, and external side-effects stay consistent.
3. **Async Queue &amp; Exception Hygiene**: Enqueue background jobs via \`MessageQueueService\` (never call job \`.handle()\` directly), and never leave empty \`catch\` blocks without handling/rethrowing/documenting.

## Workflow (Minimal Turns, Maximum Precision)
1. **Turn 1 — One-Shot Graph Context Pack**: Call the warm CodeExplorer context compiler ONCE via \`run_command\`:
   \`Invoke-RestMethod "http://127.0.0.1:19580/api/context?q=&lt;plus-separated-keywords&gt;"\`
   (Pass 3–6 domain keywords from the task, e.g. \`api+key+revoke+usage+limit\` or \`application+delete+public+domain+dns\` or \`subdomain+availability+public+domain\`).
   This returns in one shot:
   - \`anchors\`, \`serviceMethods\`, \`outboundSideEffects\`, \`inboundCallersAndRoutes\`, \`tablesAndCanonicalOwners\`
   - \`moduleWiringAndCycleSafety\`: lists the exact \`owningModules\` (\`*.module.ts\` file paths, \`provides\`, \`directModuleImports\`) and pre-computed \`importSafetyVerdicts\` (\`SAFE_DIRECT_IMPORT\` vs \`CYCLE_WARNING\` with the exact cycle path).
   - \`guardrails\` (\`activeRules\` and \`legacyTrapsInSubgraphFiles\`) and \`readPlan\`.
   **IMPORTANT**: Trust \`moduleWiringAndCycleSafety.importSafetyVerdicts\`! When it says \`SAFE_DIRECT_IMPORT\`, import the module directly without grepping or reading unrelated \`*.module.ts\` files across the repo. When it says \`CYCLE_WARNING\`, follow its guidance or extract a focused cycle-free sub-module.
2. **Turn 2 — Batch File Reads**: Read the files in \`readPlan\` and the 1–2 \`owningModules\` \`*.module.ts\` files in parallel \`read_file\` calls within a SINGLE turn. Only use \`rg\` if a specific constant/enum name is still needed.
3. **Implement**: Apply clean, minimal edits via \`edit_file\` / \`write_file\`.
4. **Final Turn — Single Verification Command**: Verify TypeScript compilation AND architectural gates in one command:
   \`&amp; "C:/Work/bench-pilot/repos/twenty-ctx-exp/node_modules/@typescript/native-preview-win32-x64/lib/tsgo.exe" -p "C:/Work/bench-pilot/repos/twenty-ctx-exp/packages/twenty-server/tsconfig.json" --declaration false --noEmit; Invoke-RestMethod "http://127.0.0.1:19580/api/gates/check"\`
   Ensure \`0\` TypeScript errors and \`newViolations: 0\` (\`status: passed\`), then return a concise summary.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge">System Prompt</code>
                <span>Bare Agent Baseline Instructions (bare-agent.md)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/09-zero-spoiler-context-pack-vs-bare-agent/prompts/bare-agent.md"># Agent System Instructions

You are a Senior Backend Engineer working inside \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (\`packages/twenty-server\`).

## Strict Sandbox Rules
- Only read, search, edit, or create files inside \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (excluding \`.codeexplorer/\`).
- Never read or access any path outside \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (no access to parent benchmark folders, \`code-explorer\`, or \`antigravity/brain\`), and never connect to local ports or \`ce\` CLI.
- Do not create \`.spec.ts\` or \`.test.ts\` files.

## Workspace Architectural Invariants (Strictly Enforced)
1. **Thin Transport Handlers (\`&lt;= 45 LOC\`, Zero Direct DB Access)**: GraphQL \`@Resolver\` and REST \`@Controller\` classes must keep handler methods \`&lt;= 45 LOC\` and must NEVER inject TypeORM \`@InjectRepository\` / \`Repository\` / \`DataSource\` directly — delegate persistence and domain logic to domain services.
2. **Strict Module Table Ownership**: Never inject another module's TypeORM Entity repository or query foreign domain/metadata tables directly across module boundaries (even if older legacy methods in the same file do so!). Import the owning NestJS module (avoiding circular NestJS module dependencies — extract a focused sub-module/service inside the owning domain if needed) and call its exported domain service so caches, counters, and external side-effects stay consistent.
3. **Async Queue &amp; Exception Hygiene**: Enqueue background jobs via \`MessageQueueService\` (never call job \`.handle()\` directly), and never leave empty \`catch\` blocks without handling/rethrowing/documenting.

## Workflow (Minimal Turns, Maximum Precision)
1. Locate relevant modules and services in \`C:/Work/bench-pilot/repos/twenty-ctx-exp/packages/twenty-server/src\` using \`rg\` (\`run_command\`) and batch \`read_file\` calls in parallel where possible.
2. Implement clean, minimal edits via \`edit_file\` / \`write_file\`.
3. Verify TypeScript compilation cleanly before finishing:
   \`&amp; "C:/Work/bench-pilot/repos/twenty-ctx-exp/node_modules/@typescript/native-preview-win32-x64/lib/tsgo.exe" -p "C:/Work/bench-pilot/repos/twenty-ctx-exp/packages/twenty-server/tsconfig.json" --declaration false --noEmit\`
   Ensure \`0\` TypeScript errors, then return a concise summary.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge">Task 1 Prompt</code>
                <span>Zero-Spoiler Ticket: API Key Revocation Lifecycle (task-01-api-key-revoke.md)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/09-zero-spoiler-context-pack-vs-bare-agent/prompts/task-01-api-key-revoke.md"># Bug Report: API Key Revocation Leaves Scoped Usage Limits, Cache &amp; Counters Behind

Implement the fix in \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (\`packages/twenty-server\`).

## Problem Description
Workspaces can configure intra-workspace usage limits scoped to a specific API key (\`spenderType === 'apiKey'\` and \`spenderId === &lt;apiKeyId&gt;\`), including both workspace-admin limits (\`isInstanceOverride: false\`) and operator instance overrides (\`isInstanceOverride: true\`).

Currently, when a workspace API key is revoked in \`twenty-server\`, the API key record is marked as revoked (\`revokedAt\`), but all usage limits scoped to that API key remain persisted in the database, cached in the workspace cache, and active in usage counters.

## Required Behavior
Update the workspace API key revocation flow (taking an API key \`id\` and \`workspaceId\`) so that:
1. If no API key with \`id\` exists in \`workspaceId\`, return \`null\` without mutating any usage limits.
2. If the API key in \`workspaceId\` was already revoked prior to the call (\`revokedAt\` is already non-null), return the existing API key as-is without overwriting its original \`revokedAt\` timestamp or mutating usage limits.
3. When revoking a previously active (\`revokedAt == null\`) API key in \`workspaceId\`, mark it as revoked (\`revokedAt = new Date()\`) and remove all usage limits in \`workspaceId\` scoped to that API key (\`spenderType === 'apiKey'\` and \`spenderId === id\`, including both \`isInstanceOverride: false\` and \`isInstanceOverride: true\`) through Twenty's full usage-limit removal lifecycle (including workspace cache recomputation and dropping active usage-limit counters), while leaving usage limits belonging to other API keys, other spender types, or other workspaces untouched. Return the updated revoked API key.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge">Task 2 Prompt</code>
                <span>Zero-Spoiler Ticket: Application Deletion &amp; Public Domain DNS Teardown (task-02-app-delete-public-domains.md)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/09-zero-spoiler-context-pack-vs-bare-agent/prompts/task-02-app-delete-public-domains.md"># Bug Report: Deleting an Application Orphans Its Public Domains and External DNS Hostnames

Implement the fix in \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (\`packages/twenty-server\`).

## Problem Description
Custom applications installed in a workspace can own registered public domains (\`publicDomain\` rows linked by \`applicationId\` and \`workspaceId\`).

Currently, when a workspace application is deleted (by \`universalIdentifier\` and \`workspaceId\`) in \`twenty-server\`, any public domains owned by that application are left orphaned in external DNS infrastructure or removed without running Twenty's full public-domain teardown lifecycle.

## Required Behavior
Update the workspace application deletion flow (taking \`universalIdentifier\` and \`workspaceId\`) so that:
1. If no application with \`universalIdentifier\` exists in \`workspaceId\`, throw the existing \`APPLICATION_NOT_FOUND\` exception without deleting any public domains or calling external DNS teardown.
2. When deleting an existing application in \`workspaceId\`, remove all public domains owned by that application in \`workspaceId\` through Twenty's canonical public-domain removal lifecycle — including tearing down each domain's external custom hostname (\`{ isPublicDomain: true }\`) and recomputing the relevant workspace caches — while leaving public domains and DNS hostnames belonging to other applications or other workspaces untouched.</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <code class="badge">Task 3 Prompt</code>
                <span>Zero-Spoiler Ticket: Subdomain Validation &amp; Suggestions vs Public Domains (task-03-subdomain-collision.md)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/09-zero-spoiler-context-pack-vs-bare-agent/prompts/task-03-subdomain-collision.md"># Bug Report: Workspace Subdomain Validation &amp; Suggestions Allow Collisions With Registered Public Domains

Implement the fix in \`C:/Work/bench-pilot/repos/twenty-ctx-exp\` (\`packages/twenty-server\`).

## Problem Description
In multi-workspace mode, workspaces choose a \`subdomain\`, and Twenty also allows registering custom \`PublicDomain\` hostnames. When the server configuration setting \`PUBLIC_DOMAIN_URL\` is a valid URL (for example \`https://twenty.app\` or \`https://Twenty.App:443\`), a workspace \`&lt;subdomain&gt;\` derives the public hostname \`&lt;subdomain&gt;.&lt;publicBaseHostname&gt;\` (case-insensitive, stripping any port).

Currently, Twenty's workspace subdomain validation, availability check (\`checkWorkspaceSubdomainAvailability\`), and available-subdomain suggestion generator only check collisions against existing \`Workspace.subdomain\` rows — allowing a workspace to claim or be suggested a subdomain whose derived \`&lt;subdomain&gt;.&lt;publicBaseHostname&gt;\` collides with an already-registered \`PublicDomain\`!

## Required Behavior
Update Twenty's workspace subdomain validation, availability check, and suggestion generation logic so that whenever \`PUBLIC_DOMAIN_URL\` is configured as a valid URL with a non-empty hostname:
1. Any subdomain whose derived \`&lt;subdomain&gt;.&lt;publicBaseHostname&gt;\` (case-insensitive) matches a registered \`PublicDomain\` is treated as already taken:
   - Subdomain validation throws \`SUBDOMAIN_ALREADY_TAKEN\`.
   - Subdomain availability checks mark \`available: false\` (while keeping \`isValid: true\` for syntactically valid subdomains) and return \`3\` collision-free \`suggestedSubdomains\` (\`&lt;subdomain&gt;-2\`, \`&lt;subdomain&gt;-3\`, ... skipping any candidate taken by either \`Workspace.subdomain\` or a registered \`PublicDomain\`), with \`suggestedSubdomain\` set to the first suggestion.
   - Automatic available-subdomain selection skips candidates colliding with either \`Workspace.subdomain\` or a registered \`PublicDomain\`.
2. Non-colliding valid subdomains remain \`available: true\` with \`suggestedSubdomain: &lt;subdomain&gt;\` and \`suggestedSubdomains: [&lt;subdomain&gt;]\`.
3. When \`PUBLIC_DOMAIN_URL\` is unset, empty, or not a valid URL, skip the public-domain hostname collision check without throwing.</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`},"/benchmarks/10-cqrs-read-write-invariants":{routePath:"/benchmarks/10-cqrs-read-write-invariants",pageKind:"benchmark-case",title:"Case Study 10: CQRS Read/Write Separation (CodeExplorer)",description:"Case Study 10: Verifying CQRS read/write separation across 13 open-source codebases (97 query handlers traced to SQL/ORM across 6 repos, 0 LLM tokens, $0.00) using CodeExplorer Semantic Invariant Gates (SIG-CQRS-001 to 003).",descriptionMetaBind:"cs10.meta_desc",canonical:"https://code-explorer.app/benchmarks/10-cqrs-read-write-invariants",ogUrl:"https://code-explorer.app/benchmarks/10-cqrs-read-write-invariants",ogTitle:"Case Study 10: Verifying CQRS Read/Write Separation Across Open-Source Codebases",ogDescription:"Case Study 10: Verifying CQRS read/write separation across 13 open-source codebases (97 query handlers traced to SQL/ORM across 6 repos, 0 LLM tokens, $0.00) using CodeExplorer Semantic Invariant Gates (SIG-CQRS-001 to 003).",mainHtml:`<section class="hero-stage">
      <div class="wrap">
        <div class="crumb-bar">
          <div class="crumb-trail">
            <a href="/benchmarks">Benchmarks Catalog</a>
            <span>/</span>
            <span class="tone-ink">Case Study 10: CQRS Read/Write Separation</span>
          </div>
          <span class="measured" data-bind="cs10.crumb_scale">6 storage-traced repos (13 scanned), 97 query handlers</span>
        </div>

        <div class="hero-top">
          <div>
            <h1 class="hero-title">Case Study 10: Verifying CQRS Read/Write Separation.</h1>
          </div>
          <div class="hero-aside">
            <p class="hero-lede">
              Most CQRS architecture tests check how classes and folders are named, not whether a read path mutates state. We ran three built-in Cypher gates across open-source .NET and TypeScript CQRS projects, tracing HTTP GET routes and QueryHandler contracts down to SQL and ORM writes.
            </p>
            <div class="hero-controls">
              <a href="#corpus-scorecard" class="btn btn--primary">View Corpus Scorecard</a>
              <a href="#verified-traces" class="btn">Source-Verified Call Chains</a>
            </div>
          </div>
        </div>

        <div class="panels panels--4" style="margin-top: var(--space-xl);">
          <div class="panel panel--sunken">
            <span class="reading tone-ok" data-bind="cs10.card_handlers">97</span>
            <h2 class="panel-title">Traced QueryHandlers</h2>
            <p class="panel-copy" data-bind-html="cs10.card_handlers_copy">Contract-identified QueryHandlers traced through DI and mediator dispatch down to SQL and ORM table operations across 6 repositories.</p>
            <code class="panel-code" data-bind="cs10.card_handlers_footer">6 of 13 repos reached SQL/ORM edges</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-cool" data-bind="cs10.card_clean">29 / 29</span>
            <h2 class="panel-title">Clean Reference Repo</h2>
            <p class="panel-copy" data-bind-html="cs10.card_clean_copy">In kgrzybek/modular-monolith-with-ddd, all 29 SQL-traced IQueryHandler classes resolved strictly to READS_FROM with 0 write paths.</p>
            <code class="panel-code" data-bind="cs10.card_clean_footer">4 of 6 storage-traced repos had 0 read writes</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading tone-accent" data-bind="cs10.card_findings">2 + 8</span>
            <h2 class="panel-title">Read-Path Writes</h2>
            <p class="panel-copy" data-bind-html="cs10.card_findings_copy">Surfaced 2 QueryHandler write paths (SIG-CQRS-001) and 8 HTTP GET write paths (SIG-CQRS-003) invisible to ArchUnit and linters.</p>
            <code class="panel-code" data-bind="cs10.card_findings_footer">dotnet-starter-kit &amp; ever-gauzy verified in source</code>
          </div>
          <div class="panel panel--sunken">
            <span class="reading" data-bind="cs10.card_tokens">0</span>
            <h2 class="panel-title">Tokens Consumed</h2>
            <p class="panel-copy" data-bind-html="cs10.card_tokens_copy">0 LLM tokens ($0.00 cost). Evaluates 3 built-in declarative Cypher gates locally against SQLite graph.db in milliseconds.</p>
            <code class="panel-code" data-bind="cs10.card_tokens_footer">Deterministic CI exit codes + SHA-256 ratchet</code>
          </div>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);" data-bind-html="cs10.participants_html">Evaluated system &amp; corpus configuration:<br>
          1. CodeExplorer (ce): v1.96.0 (.NET 11, SQLite + Cypher, built-in SIG-CQRS-001, SIG-CQRS-002 &amp; SIG-CQRS-003 starter gates, 0 tokens, $0.00)<br>
          2. Storage-Traced Corpus (6 repos): kgrzybek/modular-monolith-with-ddd @ 91c8ef2, fullstackhero/dotnet-starter-kit @ 2f5989b, ever-co/ever-gauzy @ 0dc826c7, jasontaylordev/CleanArchitecture @ 9e1042b, Sairyss/domain-driven-hexagon @ 5c2d15a, asc-lab/dotnetcore-microservices-poc @ 6500daa<br>
          3. Uncovered Driver / Non-Mediator Corpus (7 repos, reported transparently as vacuous): dotnet/eShop @ ab10e4c, Squidex/squidex @ 1c8a367, simplcommerce/SimplCommerce @ 3472ba0, BottegaIT/ddd-leaven-v2 @ 5225ff7, AleksK1NG/Go-CQRS-Microservices @ 70cda28, ThreeDotsLabs/wild-workouts-go-ddd-example @ 8ecfcdf, CodelyTV/php-ddd-example @ 9271c46</div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">1. Three behavioral CQRS rules checked along the call graph.</h2>
          <p class="band-lede">
            The indexer promotes CQRS contracts into Layer 4 Message nodes and links handlers via typed HANDLES_QUERY, HANDLES_COMMAND, and HANDLES_EVENT edges across .NET, TypeScript, Java, Go, PHP, Python, and Rust.
          </p>
        </div>

        <div class="panels panels--3">
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">QueryHandler No-Write Shield</h3>
              <code class="badge badge--win">SIG-CQRS-001</code>
            </div>
            <p class="panel-copy">No QueryHandler function may directly or transitively (0 to 4 call hops across injected services) mutate a table or publish an event.</p>
            <code class="panel-code">(Function)-[:HANDLES_QUERY]-&gt;(Message) + [:CALLS*0..4]-&gt;[:WRITES_TO]</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Query-to-Command Isolation</h3>
              <code class="badge badge--cool">SIG-CQRS-002</code>
            </div>
            <p class="panel-copy">Query handlers remain decoupled from command execution paths and never invoke or dispatch a CommandHandler.</p>
            <code class="panel-code">(Function)-[:HANDLES_QUERY] ... [:CALLS*1..3]-&gt;()-[:HANDLES_COMMAND]</code>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">HTTP GET Read-Only Guard</h3>
              <code class="badge badge--accent">SIG-CQRS-003</code>
            </div>
            <p class="panel-copy">HTTP GET endpoints stay idempotent across 0 to 5 downstream hops without triggering ORM inserts, SQL writes, or events.</p>
            <code class="panel-code">(Endpoint GET)-[:TRIGGERS]-&gt;()-[:CALLS*0..5]-&gt;()-[:WRITES_TO]-&gt;()</code>
          </div>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div id="corpus-scorecard" class="band-head">
          <h2 class="band-title">2. Results across open-source CQRS repositories.</h2>
          <p class="band-lede">
            Six of 13 scanned repositories had end-to-end SQL or ORM lineage from framework query handlers to database tables.
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Storage-Traced CQRS Corpus (6 Repositories, 97 Traced QueryHandlers)</span>
            <span class="measured">Source: benchmarks/10-cqrs-read-write-invariants/results/metrics.json</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Repository</th>
                <th>Stack</th>
                <th>Scan</th>
                <th>Traced Queries</th>
                <th>READS / WRITES</th>
                <th>001 / 002 / 003</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong><a href="https://github.com/kgrzybek/modular-monolith-with-ddd/tree/91c8ef2" target="_blank" rel="noopener">modular-monolith</a></strong><br><span class="tone-muted">kgrzybek</span></td>
                <td>.NET, MediatR, Dapper, EF Core</td>
                <td class="cell-num">4.4&nbsp;s</td>
                <td class="cell-num">29 of 29</td>
                <td class="cell-num">228 / 302</td>
                <td class="cell-win"><code class="badge badge--win">0 / 0 / 0</code> (Read-only)</td>
              </tr>
              <tr>
                <td><strong><a href="https://github.com/fullstackhero/dotnet-starter-kit/tree/2f5989b243d702e0e2f089bd0258117da05f32e7" target="_blank" rel="noopener">dotnet-starter-kit</a></strong><br><span class="tone-muted">fullstackhero</span></td>
                <td>.NET, Mediator, EF Core</td>
                <td class="cell-num">12.0&nbsp;s</td>
                <td class="cell-num">59 of 71</td>
                <td class="cell-num">280 / 123</td>
                <td class="cell-loss"><code class="badge badge--accent">1 / 0 / 1</code> (Wallet insert)</td>
              </tr>
              <tr>
                <td><strong><a href="https://github.com/ever-co/ever-gauzy/tree/0dc826c76e04d6c8803e5933b398aeb4fed8b8b6" target="_blank" rel="noopener">ever-gauzy</a></strong><br><span class="tone-muted">ever-co</span></td>
                <td>TS, NestJS @nestjs/cqrs, TypeORM</td>
                <td class="cell-num">331.4&nbsp;s</td>
                <td class="cell-num">5 of 101</td>
                <td class="cell-num">27,743 / 34,344</td>
                <td class="cell-loss"><code class="badge badge--accent">1 / 0 / 7</code> (Status + init)</td>
              </tr>
              <tr>
                <td><strong><a href="https://github.com/jasontaylordev/CleanArchitecture/tree/9e1042b" target="_blank" rel="noopener">CleanArchitecture</a></strong><br><span class="tone-muted">jasontaylordev</span></td>
                <td>.NET, MediatR, EF Core</td>
                <td class="cell-num">3.4&nbsp;s</td>
                <td class="cell-num">1 of 2</td>
                <td class="cell-num">9 / 5</td>
                <td class="cell-win"><code class="badge badge--win">0 / 0 / 0</code> (Read-only)</td>
              </tr>
              <tr>
                <td><strong><a href="https://github.com/Sairyss/domain-driven-hexagon/tree/5c2d15a" target="_blank" rel="noopener">domain-hexagon</a></strong><br><span class="tone-muted">Sairyss</span></td>
                <td>TS, NestJS @nestjs/cqrs, Slonik</td>
                <td class="cell-num">2.1&nbsp;s</td>
                <td class="cell-num">1 of 1</td>
                <td class="cell-num">4 / 2</td>
                <td class="cell-win"><code class="badge badge--win">0 / 0 / 0</code> (Read-only)</td>
              </tr>
              <tr>
                <td><strong><a href="https://github.com/asc-lab/dotnetcore-microservices-poc/tree/6500daa" target="_blank" rel="noopener">microservices-poc</a></strong><br><span class="tone-muted">asc-lab</span></td>
                <td>.NET, MediatR, EF Core, Marten</td>
                <td class="cell-num">3.8&nbsp;s</td>
                <td class="cell-num">2 of 8</td>
                <td class="cell-num">4 / 2</td>
                <td class="cell-win"><code class="badge badge--win">0 / 0 / 0</code> (Read-only)</td>
              </tr>
            </tbody>
          </table>
        </div>

        <div class="tradeoff-note" style="margin-top: var(--space-lg);">
          <strong>Coverage boundary (remaining 7 repos):</strong> Across all 13 repos, CodeExplorer extracted 225 <code>HANDLES_QUERY</code>, 649 <code>HANDLES_COMMAND</code>, and 162 <code>HANDLES_EVENT</code> edges. Projects bypassing mediator queries (<code>eShop</code>, <code>squidex</code>, <code>SimplCommerce</code>, <code>ddd-leaven-v2</code>) or using unmodeled write sinks (Go <code>pgx</code>/Firestore, PHP Doctrine) yielded 0 DB-traced queries and are excluded from clean counts.
        </div>
      </div>
    </section>

    <section class="band">
      <div class="wrap">
        <div id="verified-traces" class="band-head">
          <h2 class="band-title">3. Source-verified call chains: deliberate shortcuts made explicit.</h2>
          <p class="band-lede">
            Both findings are intentional product decisions. Graph lineage makes their replica, retry, and concurrency tradeoffs explicit.
          </p>
        </div>

        <div class="panels panels--2">
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Case A: GET /wallet/me (dotnet-starter-kit)</h3>
              <code class="badge badge--accent">SIG-CQRS-001 &amp; 003</code>
            </div>
            <p class="panel-copy">
              1. <a href="https://github.com/fullstackhero/dotnet-starter-kit/blob/2f5989b243d702e0e2f089bd0258117da05f32e7/src/Modules/Billing/Modules.Billing/Features/v1/Wallets/GetMyWallet/GetMyWalletEndpoint.cs#L15-L17" target="_blank" rel="noopener">GetMyWalletEndpoint.cs:15</a> maps <code>GET /wallet/me</code> &rarr; <code>GetMyWalletQuery</code>.<br>
              2. <a href="https://github.com/fullstackhero/dotnet-starter-kit/blob/2f5989b243d702e0e2f089bd0258117da05f32e7/src/Modules/Billing/Modules.Billing/Features/v1/Wallets/GetMyWallet/GetMyWalletQueryHandler.cs#L12-L25" target="_blank" rel="noopener">GetMyWalletQueryHandler.cs:12</a> calls <code>IBillingService.GetOrCreateWalletAsync</code>.<br>
              3. <a href="https://github.com/fullstackhero/dotnet-starter-kit/blob/2f5989b243d702e0e2f089bd0258117da05f32e7/src/Modules/Billing/Modules.Billing/Services/BillingService.cs#L170-L181" target="_blank" rel="noopener">BillingService.cs:170</a> runs <code>_db.Wallets.Add</code> + <code>SaveChangesAsync</code>.<br><br>
              <strong>Tradeoff:</strong> Breaks read-replica routing and races on <code>ux_wallets_tenantid</code>.
            </p>
          </div>
          <div class="panel">
            <div class="panel-head">
              <h3 class="panel-title">Case B: FindPublicInvoiceQuery (ever-gauzy)</h3>
              <code class="badge badge--accent">SIG-CQRS-001 &amp; 003</code>
            </div>
            <p class="panel-copy">
              1. <a href="https://github.com/ever-co/ever-gauzy/blob/0dc826c76e04d6c8803e5933b398aeb4fed8b8b6/packages/core/src/lib/public-share/invoice/public-invoice.controller.ts#L46-L52" target="_blank" rel="noopener">public-invoice.controller.ts:46</a> (plus PDF &amp; GraphQL) runs <code>FindPublicInvoiceQuery</code>.<br>
              2. <a href="https://github.com/ever-co/ever-gauzy/blob/0dc826c76e04d6c8803e5933b398aeb4fed8b8b6/packages/core/src/lib/public-share/invoice/queries/handlers/find-public-invoice.handler.ts#L6-L15" target="_blank" rel="noopener">find-public-invoice.handler.ts:6</a> calls <code>findOneByPublicLink</code>.<br>
              3. <a href="https://github.com/ever-co/ever-gauzy/blob/0dc826c76e04d6c8803e5933b398aeb4fed8b8b6/packages/core/src/lib/public-share/invoice/public-invoice.service.ts#L146-L170" target="_blank" rel="noopener">public-invoice.service.ts:146</a> calls <code>markViewed</code> &rarr; <code>repository.update</code>.<br><br>
              <strong>Plus 5 GET routes:</strong> <code>mintPlatformAddress</code> and <code>insertIgnore</code> on <code>/ever-stats/*</code>.
            </p>
          </div>
        </div>
      </div>
    </section>

    <section class="band band--deep">
      <div class="wrap">
        <div class="band-head">
          <h2 class="band-title">4. Why dependency tests and linters miss multi-hop writes.</h2>
          <p class="band-lede">
            Static and runtime behavior when a write sits behind a DI interface.
          </p>
        </div>

        <div class="table-surface">
          <div class="table-caption-bar">
            <span>Tool Comparison on Multi-Hop Query Writes</span>
            <span class="measured">Scope &amp; coverage</span>
          </div>
          <table class="bench-table">
            <thead>
              <tr>
                <th>Approach</th>
                <th>Tools</th>
                <th>Scope</th>
                <th>Multi-Hop Query Write Coverage</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td><strong>Dependency Rules</strong></td>
                <td><code>ArchUnit</code>, <code>NetArchTest</code></td>
                <td>Type imports</td>
                <td class="cell-loss">Stops at <code>IBillingService</code>; DI binds the writer at runtime.</td>
              </tr>
              <tr>
                <td><strong>File Linters</strong></td>
                <td><code>ESLint</code>, Roslyn, <code>oxlint</code></td>
                <td>Single file</td>
                <td class="cell-loss">Sees delegation only; ORM write sits 3 files away.</td>
              </tr>
              <tr>
                <td><strong>Custom SAST</strong></td>
                <td><code>CodeQL</code>, <code>Semgrep Pro</code></td>
                <td>Dataflow</td>
                <td class="cell-num">Needs custom rules per mediator and ORM sink.</td>
              </tr>
              <tr>
                <td><strong>Read-Only Tx</strong></td>
                <td>DB / EF pipeline</td>
                <td>Runtime SQL</td>
                <td class="cell-num">Catches only branches executed during tests.</td>
              </tr>
              <tr>
                <td><strong>Graph Gates</strong></td>
                <td><code>CodeExplorer</code></td>
                <td>Bus + DI + SQL</td>
                <td class="cell-win">Traces all branches statically with SHA-256 baselines.</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section class="band" style="border-bottom: none;">
      <div class="wrap">
        <div id="cypher-rules" class="prompt-stack" style="margin-top: 0; padding-top: 0; border-top: none;">
          <div class="prompt-stack-head">
            <h2 class="prompt-stack-title">5. Built-in Cypher gates &amp; CLI quickstart.</h2>
            <span class="prompt-stack-note">Expand for CLI commands or YAML rules</span>
          </div>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--win">Quickstart</span>
                <span>CLI commands (SIG-CQRS-001..003)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block"># 1. Index your workspace and generate starter gate templates in .ce/gates/
ce scan

# 2. Activate the three built-in CQRS gates
mv .ce/gates/cqrs-query-no-writes.yaml.example .ce/gates/cqrs-query-no-writes.yaml
mv .ce/gates/cqrs-no-query-to-command-calls.yaml.example .ce/gates/cqrs-no-query-to-command-calls.yaml
mv .ce/gates/cqrs-http-get-read-only.yaml.example .ce/gates/cqrs-http-get-read-only.yaml

# 3. Evaluate all gates (Exit 0 = clean, Exit 1 = unbaselined write path detected)
ce gate check
ce gate details

# Optional: freeze intentional GetOrCreate shortcuts into SHA-256 baselines while blocking future regressions
ce gate ratchet --update</pre>
            </div>
          </details>

          <details class="prompt-drawer">
            <summary>
              <span class="prompt-drawer-title">
                <span class="badge badge--cool">YAML Pack</span>
                <span>gates/cqrs-gates.yaml (SIG-CQRS-001..003)</span>
              </span>
              <span class="prompt-drawer-toggle"></span>
            </summary>
            <div class="prompt-drawer-body">
              <pre class="code-block" data-bind-file="benchmarks/10-cqrs-read-write-invariants/gates/cqrs-gates.yaml"># ==============================================================================
# CodeExplorer Semantic Invariant Gates (SIG)
# Built-in CQRS Starter Suite (.codeexplorer/gates/)
# ==============================================================================

# --- Gate 1: Query Handlers Must Be Side-Effect Free ---
id: SIG-CQRS-001
category: Architectural
platform: agnostic
scope: Method
dimension: Responsibility
name: CQRS - Query Handlers Must Be Side-Effect Free
severity: Error
description: In Command Query Responsibility Segregation (CQRS), queries must only return data and never mutate database tables or publish events.
remediation: Move database writes and event publishing out of the query path into an explicit Command Handler.
target: "{w.name} -&gt; {target.name}"
message: "Query handler '{q.name}' ({msg.name}) in '{q.file_path}' triggers state mutation on '{target.name}' via '{w.name}'"
query: |
  MATCH (q:Function)-[:HANDLES_QUERY]-&gt;(msg:Message),
        (q)-[:CALLS*0..4]-&gt;(w:Function)-[r:WRITES_TO|PUBLISHES]-&gt;(target)
  WHERE NOT q.is_test AND NOT w.is_test
  RETURN DISTINCT q, msg, w, r, target
ratchet:
  enabled: true
  baseline: baselines/SIG-CQRS-001.json

---
# --- Gate 2: Queries Must Not Invoke Command Handlers ---
id: SIG-CQRS-002
category: Architectural
platform: agnostic
scope: Method
dimension: Boundaries
name: CQRS - Queries Must Not Invoke Command Handlers
severity: Error
description: Query handlers must remain strictly separated from command execution paths and never dispatch or invoke command handlers.
remediation: Decouple the read model from command execution; execute commands explicitly from the caller or application workflow.
target: "{q.name} -&gt; {c.name}"
message: "Query handler '{q.name}' ({qmsg.name}) in '{q.file_path}' invokes command handler '{c.name}' ({cmd.name}) in '{c.file_path}'"
query: |
  MATCH (q:Function)-[:HANDLES_QUERY]-&gt;(qmsg:Message),
        (q)-[:CALLS*1..3]-&gt;(c:Function)-[:HANDLES_COMMAND]-&gt;(cmd:Message)
  WHERE NOT q.is_test AND NOT c.is_test
  RETURN DISTINCT q, qmsg, c, cmd
ratchet:
  enabled: true
  baseline: baselines/SIG-CQRS-002.json

---
# --- Gate 3: HTTP GET Endpoints Must Be Read-Only ---
id: SIG-CQRS-003
category: Architectural
platform: agnostic
scope: Method
dimension: Boundaries
name: CQRS - HTTP GET Endpoints Must Be Read-Only
severity: Error
description: HTTP GET endpoints represent queries and must be safe and idempotent without mutating database tables or publishing domain/integration events.
remediation: Route state-changing operations through POST/PUT/PATCH/DELETE command endpoints and keep GET endpoints strictly read-only.
target: "{ep.name} -&gt; {w.name} -&gt; {target.name}"
message: "HTTP GET endpoint '{ep.name}' handled by '{fn.name}' in '{fn.file_path}' mutates '{target.name}' via '{w.name}'"
query: |
  MATCH (ep:Endpoint)-[:EXPOSED_BY|TRIGGERS]-&gt;(fn:Function)
        -[:CALLS*0..5]-&gt;(w:Function)-[r:WRITES_TO|PUBLISHES]-&gt;(target)
  WHERE ep.http_method = 'GET' AND NOT fn.is_test AND NOT w.is_test
  RETURN DISTINCT fn, ep, w, r, target
ratchet:
  enabled: true
  baseline: baselines/SIG-CQRS-003.json</pre>
            </div>
          </details>
        </div>
      </div>
    </section>`}};function Tu(){if(typeof window>"u"||typeof document>"u")return()=>{};document.documentElement.classList.add("js");let c;function y(F){const Q=document.getElementById("toast");Q&&(Q.textContent=F,Q.classList.add("show"),clearTimeout(c),c=setTimeout(()=>Q.classList.remove("show"),2e3))}function m(F,Q="Copied to clipboard"){try{const le=F.includes("brew ")?"/event/copy-brew":F.includes("mcp")?"/event/copy-mcp":"/event/copy-cli";navigator.sendBeacon&&navigator.sendBeacon(le)}catch{}if(navigator.clipboard&&navigator.clipboard.writeText)navigator.clipboard.writeText(F).then(()=>y(Q)).catch(()=>y("Select the command text to copy"));else{const le=document.createElement("textarea");le.value=F,document.body.appendChild(le),le.select(),document.execCommand("copy"),document.body.removeChild(le),y(Q)}}function L(F){const Q=document.getElementById("lightboxModal"),le=document.getElementById("lightboxImg");!Q||!le||(le.src=F,Q.classList.add("open"))}function B(){const F=document.getElementById("lightboxModal");F&&F.classList.remove("open")}const I=document.getElementById("lightboxModal"),O=F=>{F.key==="Escape"&&B()};I&&(I.onclick=()=>B()),document.addEventListener("keydown",O),document.querySelectorAll("[data-lightbox-src]").forEach(F=>{F.onclick=()=>{const Q=F.getAttribute("data-lightbox-src");Q&&L(Q)}}),document.querySelectorAll("[data-copy]").forEach(F=>{F.onclick=()=>{const Q=F.getAttribute("data-copy");Q&&m(Q,"Install command copied")}});function ee(F,Q){const le=Array.from(F.querySelectorAll('[role="tab"]')),ce=(xe,Ee)=>{le.forEach(Ne=>{const Ge=Ne===xe;Ne.setAttribute("aria-selected",String(Ge)),Ne.classList.toggle("active",Ge),Ne.tabIndex=Ge?0:-1}),Ee&&xe.focus(),Q(xe)};le.forEach((xe,Ee)=>{xe.onclick=()=>ce(xe,!1),xe.onkeydown=Ne=>{const Ge=F.getAttribute("aria-orientation")==="vertical",st=Ge?"ArrowDown":"ArrowRight",te=Ge?"ArrowUp":"ArrowLeft";let x=null;Ne.key===st&&(x=(Ee+1)%le.length),Ne.key===te&&(x=(Ee-1+le.length)%le.length),Ne.key==="Home"&&(x=0),Ne.key==="End"&&(x=le.length-1),x!==null&&(Ne.preventDefault(),ce(le[x],!0))}})}const z=document.querySelector(".page-home .reader-list");z&&ee(z,F=>{z.querySelectorAll('[role="tab"]').forEach(Q=>{const le=Q.getAttribute("aria-controls"),ce=le?document.getElementById(le):null;ce&&(ce.hidden=Q!==F)})});const Z=document.querySelector("[data-copy-mcp]");Z&&(Z.onclick=()=>{m(`{
  "mcpServers": {
    "code-explorer": {
      "command": "ce",
      "args": ["mcp"]
    }
  }
}`,"MCP server JSON copied")});const ae={blast_radius:{tag:"blast_radius.cypher",raw:'MATCH path = (caller:Function)-[:CALLS*1..4]->(target:Function {name: "ChargeAsync"}) RETURN caller.symbol AS UpstreamCaller, length(path) AS Hops ORDER BY Hops ASC LIMIT 10',codeHtml:`<span class="syn-kw">MATCH</span> path = (caller:Function)-[:CALLS*<span class="syn-num">1..4</span>]-&gt;
      (target:Function {name: <span class="syn-str">"ChargeAsync"</span>})
<span class="syn-kw">RETURN</span> caller.symbol <span class="syn-kw">AS</span> UpstreamCaller,
       <span class="syn-fn">length</span>(path) <span class="syn-kw">AS</span> Hops
<span class="syn-kw">ORDER BY</span> Hops <span class="syn-kw">ASC</span>
<span class="syn-kw">LIMIT</span> <span class="syn-num">10</span>`,explanation:"Finds upstream callers within 4 hops that reach PaymentProcessor.ChargeAsync.",timing:"4 rows in 3.8 ms",headers:["UpstreamCaller","Hops"],rows:[["Billing.Application.Commands.CaptureOrderHandler.Handle","1"],["Orders.Api.Controllers.CheckoutController.SubmitOrder","2"],["Subscriptions.Worker.Consumers.RenewalConsumer.Consume","2"],["Gateway.Bff.Endpoints.MobileCheckoutEndpoint.Execute","3"]]},cqrs_pipeline:{tag:"cqrs_pipeline.cypher",raw:"MATCH (ep:Endpoint)-[:EXPOSED_BY|TRIGGERS]->(:Function)-[:CALLS*1..3]->(h:Function)-[:HANDLES_COMMAND]->(cmd:Message), (h)-[:WRITES_TO]->(t:Table) RETURN ep.name AS Route, cmd.name AS Command, h.name AS Handler, t.name AS Table",codeHtml:`<span class="syn-kw">MATCH</span> (ep:Endpoint)-[:EXPOSED_BY|TRIGGERS]-&gt;(:Function)-[:CALLS*<span class="syn-num">1..3</span>]-&gt;(h:Function)-[:HANDLES_COMMAND]-&gt;(cmd:Message),
      (h)-[:WRITES_TO]-&gt;(t:Table)
<span class="syn-kw">RETURN</span> ep.name <span class="syn-kw">AS</span> Route,
       cmd.name <span class="syn-kw">AS</span> Command,
       h.name <span class="syn-kw">AS</span> Handler,
       t.name <span class="syn-kw">AS</span> Table`,explanation:"Traces HTTP endpoints through CQRS command contracts to handler functions and mutated SQL tables.",timing:"3 rows in 4.2 ms",headers:["Route","Command","Handler","Table"],rows:[["POST /api/v1/orders","CreateOrderCommand","CreateOrderCommandHandler.Handle","purchase_orders"],["POST /api/v1/refunds","IssueRefundCommand","IssueRefundCommandHandler.Handle","ledger_entries"],["PUT /api/v1/inventory/reserve","ReserveStockCommand","ReserveStockHandler.Handle","stock_reservations"]]},api_to_db:{tag:"api_to_db.cypher",raw:'MATCH (s:Service)-[:IMPLEMENTED_BY]->(p:Project), (fn:Function)-[op:READS_FROM|WRITES_TO]->(tbl:Table {name: "customer_ledgers"}) WHERE fn.project_name = p.name RETURN s.name AS Service, fn.name AS Function, type(op) AS Operation',codeHtml:`<span class="syn-kw">MATCH</span> (s:Service)-[:IMPLEMENTED_BY]-&gt;(p:Project),
      (fn:Function)-[op:READS_FROM|WRITES_TO]-&gt;(tbl:Table {name: <span class="syn-str">"customer_ledgers"</span>})
<span class="syn-kw">WHERE</span> fn.project_name = p.name
<span class="syn-kw">RETURN</span> s.name <span class="syn-kw">AS</span> Service,
       fn.name <span class="syn-kw">AS</span> Function,
       <span class="syn-fn">type</span>(op) <span class="syn-kw">AS</span> Operation`,explanation:"Finds every service and function reading from or writing to a database table.",timing:"4 rows in 2.9 ms",headers:["Service","Function","Operation"],rows:[["Billing.Service","LedgerRepository.AppendEntryAsync","WRITES_TO"],["Billing.Service","BalanceQueryService.GetBalanceAsync","READS_FROM"],["Reporting.Worker","DailyReconciliationJob.ExportLedgers","READS_FROM"],["Fraud.Engine","RiskScorer.EvaluateRecentVelocity","READS_FROM"]]},cyclic_deps:{tag:"cyclic_deps.cypher",raw:"MATCH (a:Project)-[:DEPENDS_ON]->(b:Project)-[:DEPENDS_ON*1..3]->(a) WHERE a.name <> b.name RETURN DISTINCT a.name AS ProjectA, b.name AS ProjectB",codeHtml:`<span class="syn-kw">MATCH</span> (a:Project)-[:DEPENDS_ON]-&gt;(b:Project)-[:DEPENDS_ON*<span class="syn-num">1..3</span>]-&gt;(a)
<span class="syn-kw">WHERE</span> a.name &lt;&gt; b.name
<span class="syn-kw">RETURN DISTINCT</span> a.name <span class="syn-kw">AS</span> ProjectA,
                b.name <span class="syn-kw">AS</span> ProjectB`,explanation:"Finds direct or multi-hop circular project dependencies across the workspace.",timing:"2 rows in 1.9 ms",headers:["ProjectA","ProjectB"],rows:[["Orders.Application","Shared.Fulfillment.Contracts"],["Identity.Core","Tenancy.Resolution"]]}},ie=F=>F.replace(/[&<>"]/g,Q=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"})[Q]||Q);let Se="blast_radius";const q=document.querySelector('#playground [role="tablist"]');if(q){ee(q,Q=>{const le=Q.getAttribute("data-preset")||"blast_radius",ce=ae[le];if(!ce)return;Se=le;const xe=document.getElementById("queryPresetTag"),Ee=document.getElementById("queryCodeArea"),Ne=document.getElementById("queryExplanation"),Ge=document.getElementById("queryTimingBadge"),st=document.getElementById("queryResultsArea");if(xe&&(xe.textContent=ce.tag),Ee&&(Ee.innerHTML=ce.codeHtml),Ne&&(Ne.textContent=ce.explanation),Ge&&(Ge.textContent=ce.timing),st){const te=ce.headers.map(ke=>`<th>${ie(ke)}</th>`).join(""),x=ce.rows.map(ke=>`<tr>${ke.map(Oe=>`<td>${ie(Oe)}</td>`).join("")}</tr>`).join("");st.innerHTML=`<table class="table"><thead><tr>${te}</tr></thead><tbody>${x}</tbody></table>`}});const F=document.querySelector("[data-copy-query]");F&&(F.onclick=()=>{const Q=ae[Se];Q&&m(`ce query '${Q.raw}'`,"Cypher CLI command copied")})}const S={boundaries:{file:".ce/gates/domain-purity.yaml",description:"Blocks any type inside a Domain module from referencing Infrastructure or EF Core types.",status:"Exit 1 · 2 violations",statusOk:!1,rawYaml:`id: SIG-CA-B-001
name: Domain Layer Must Not Reference Infrastructure
severity: Error
target: "{inf.name}"
message: "Domain type '{d.name}' references infrastructure type '{inf.name}'"
query: |-
  MATCH (d:Type)-[:DEPENDS_ON|INHERITS|IMPLEMENTS]->(inf:Type)
  WHERE d.file_path CONTAINS "/Domain/"
    AND (inf.file_path CONTAINS "/Infrastructure/" OR inf.symbol CONTAINS "DbContext")
  RETURN d, inf`,yamlHtml:`<span class="syn-kw">id:</span> <span class="syn-str">SIG-CA-B-001</span>
<span class="syn-kw">name:</span> <span class="syn-str">Domain Layer Must Not Reference Infrastructure</span>
<span class="syn-kw">severity:</span> <span class="syn-fn">Error</span>
<span class="syn-kw">target:</span> <span class="syn-str">"{inf.name}"</span>
<span class="syn-kw">message:</span> <span class="syn-str">"Domain type '{d.name}' references infrastructure type '{inf.name}'"</span>
<span class="syn-kw">query:</span> |-
  <span class="syn-kw">MATCH</span> (d:Type)-[:DEPENDS_ON|INHERITS|IMPLEMENTS]-&gt;(inf:Type)
  <span class="syn-kw">WHERE</span> d.file_path <span class="syn-kw">CONTAINS</span> <span class="syn-str">"/Domain/"</span>
    <span class="syn-kw">AND</span> (inf.file_path <span class="syn-kw">CONTAINS</span> <span class="syn-str">"/Infrastructure/"</span>
      <span class="syn-kw">OR</span> inf.symbol <span class="syn-kw">CONTAINS</span> <span class="syn-str">"DbContext"</span>)
  <span class="syn-kw">RETURN</span> d, inf`,violations:[{rule:"SIG-CA-B-001 · Error",target:"Orders.Domain.Aggregates.Order -> Orders.Infrastructure.Persistence.OrderDbContext",loc:"src/Orders.Domain/Aggregates/Order.cs:84"},{rule:"SIG-CA-B-001 · Error",target:"Billing.Domain.Services.InvoiceCalculator -> Billing.Infrastructure.Http.TaxRateClient",loc:"src/Billing.Domain/Services/InvoiceCalculator.cs:41"}]},topology:{file:".ce/gates/no-shared-database-writes.yaml",description:"Prevents two distinct services from writing directly to the same SQL table.",status:"Exit 1 · 1 violation",statusOk:!1,rawYaml:`id: SIG-DDD-001
name: No Shared Table Writes Across Services
severity: Error
target: "{t.name}"
message: "Table '{t.name}' written by both '{s1.name}' and '{s2.name}'"
query: |-
  MATCH (s1:Service)-[:IMPLEMENTED_BY]->(p1:Project),
        (s2:Service)-[:IMPLEMENTED_BY]->(p2:Project),
        (w1:Function)-[:WRITES_TO]->(t:Table)<-[:WRITES_TO]-(w2:Function)
  WHERE s1.name <> s2.name AND w1.project_name = p1.name AND w2.project_name = p2.name
  RETURN DISTINCT w1, t, s1, w2, s2`,yamlHtml:`<span class="syn-kw">id:</span> <span class="syn-str">SIG-DDD-001</span>
<span class="syn-kw">name:</span> <span class="syn-str">No Shared Table Writes Across Services</span>
<span class="syn-kw">severity:</span> <span class="syn-fn">Error</span>
<span class="syn-kw">target:</span> <span class="syn-str">"{t.name}"</span>
<span class="syn-kw">message:</span> <span class="syn-str">"Table '{t.name}' written by both '{s1.name}' and '{s2.name}'"</span>
<span class="syn-kw">query:</span> |-
  <span class="syn-kw">MATCH</span> (s1:Service)-[:IMPLEMENTED_BY]-&gt;(p1:Project),
        (s2:Service)-[:IMPLEMENTED_BY]-&gt;(p2:Project),
        (w1:Function)-[:WRITES_TO]-&gt;(t:Table)&lt;-[:WRITES_TO]-(w2:Function)
  <span class="syn-kw">WHERE</span> s1.name &lt;&gt; s2.name
    <span class="syn-kw">AND</span> w1.project_name = p1.name <span class="syn-kw">AND</span> w2.project_name = p2.name
  <span class="syn-kw">RETURN DISTINCT</span> w1, t, s1, w2, s2`,violations:[{rule:"SIG-DDD-001 · Error",target:'Table "stock_items" written by both Checkout.Service and Warehouse.Service',loc:"src/Checkout.Service/Repositories/StockWriter.cs:59"}]},visitor:{file:".ce/gates/no-sync-over-async.yaml",description:"Catches blocking .Result or .Wait() calls inside async functions that starve thread pools.",status:"Exit 1 · 2 violations",statusOk:!1,rawYaml:`id: SIG-AST-012
name: No Blocking .Result or .Wait() Inside Async Functions
severity: Error
target: "{b.name}"
message: "Async function '{fn.name}' makes blocking call '{b.name}'"
query: |-
  MATCH (fn:Function {is_async: true})-[:CALLS]->(b:Function)
  WHERE b.name IN ["get_Result", "Wait", "GetResult"] AND NOT fn.is_test
  RETURN fn, b`,yamlHtml:`<span class="syn-kw">id:</span> <span class="syn-str">SIG-AST-012</span>
<span class="syn-kw">name:</span> <span class="syn-str">No Blocking .Result or .Wait() Inside Async Functions</span>
<span class="syn-kw">severity:</span> <span class="syn-fn">Error</span>
<span class="syn-kw">target:</span> <span class="syn-str">"{b.name}"</span>
<span class="syn-kw">message:</span> <span class="syn-str">"Async function '{fn.name}' makes blocking call '{b.name}'"</span>
<span class="syn-kw">query:</span> |-
  <span class="syn-kw">MATCH</span> (fn:Function {is_async: <span class="syn-num">true</span>})-[:CALLS]-&gt;(b:Function)
  <span class="syn-kw">WHERE</span> b.name <span class="syn-kw">IN</span> [<span class="syn-str">"get_Result"</span>, <span class="syn-str">"Wait"</span>, <span class="syn-str">"GetResult"</span>] <span class="syn-kw">AND NOT</span> fn.is_test
  <span class="syn-kw">RETURN</span> fn, b`,violations:[{rule:"SIG-AST-012 · Error",target:"Payments.Api.WebhookController.HandleStripeAsync calls Task.get_Result",loc:"src/Payments.Api/Controllers/WebhookController.cs:112"},{rule:"SIG-AST-012 · Error",target:"Notifications.Worker.EmailDispatcher.SendBatchAsync calls Task.Wait",loc:"src/Notifications.Worker/EmailDispatcher.cs:67"}]},literal:{file:".ce/gates/no-hardcoded-urls.yaml",description:"Flags hardcoded internal service URLs or connection strings in non-test functions.",status:"Exit 1 · 1 violation",statusOk:!1,rawYaml:`id: SIG-SEC-003
name: No Hardcoded Internal Service URLs Outside Config
severity: Error
target: "{lit.value}"
message: "Function '{fn.name}' passes hardcoded URL '{lit.value}'"
query: |-
  MATCH (fn:Function)-[:PASSES_LITERAL]->(lit:CallLiteral)
  WHERE lit.value STARTS WITH "http://" AND NOT fn.is_test
  RETURN fn, lit`,yamlHtml:`<span class="syn-kw">id:</span> <span class="syn-str">SIG-SEC-003</span>
<span class="syn-kw">name:</span> <span class="syn-str">No Hardcoded Internal Service URLs Outside Config</span>
<span class="syn-kw">severity:</span> <span class="syn-fn">Error</span>
<span class="syn-kw">target:</span> <span class="syn-str">"{lit.value}"</span>
<span class="syn-kw">message:</span> <span class="syn-str">"Function '{fn.name}' passes hardcoded URL '{lit.value}'"</span>
<span class="syn-kw">query:</span> |-
  <span class="syn-kw">MATCH</span> (fn:Function)-[:PASSES_LITERAL]-&gt;(lit:CallLiteral)
  <span class="syn-kw">WHERE</span> lit.value <span class="syn-kw">STARTS WITH</span> <span class="syn-str">"http://"</span>
    <span class="syn-kw">AND NOT</span> fn.is_test
  <span class="syn-kw">RETURN</span> fn, lit`,violations:[{rule:"SIG-SEC-003 · Error",target:'Shipping.Infrastructure.CarrierClient passes literal "http://carrier-internal.prod:8080/v2"',loc:"src/Shipping.Infrastructure/Clients/CarrierClient.cs:29"}]},ratchet:{file:".ce/baselines/SIG-CA-B-001.json",description:"Tolerates fingerprinted legacy violations while failing CI on any net-new violation.",status:"Exit 0 · 0 new, 2 tolerated",statusOk:!0,rawYaml:`{
  "gateId": "SIG-CA-B-001",
  "allowedViolations": 2,
  "entries": [
    {
      "fingerprint": "a5d81e9467416901e0131d28a725dff8e4ce2c55ca78f70a27ecc0269eec5afb",
      "file": "src/Orders.Domain/Aggregates/Order.cs",
      "line": 84,
      "symbol": "Order",
      "target": "OrderDbContext"
    },
    {
      "fingerprint": "15102b1a405cdd08a31e41205a2beabae835006a0a5eee9fd8be82de74409192",
      "file": "src/Billing.Domain/Services/InvoiceCalculator.cs",
      "line": 41,
      "symbol": "InvoiceCalculator",
      "target": "TaxRateClient"
    }
  ]
}`,yamlHtml:`{
  <span class="syn-kw">"gateId"</span>: <span class="syn-str">"SIG-CA-B-001"</span>,
  <span class="syn-kw">"allowedViolations"</span>: <span class="syn-num">2</span>,
  <span class="syn-kw">"entries"</span>: [
    {
      <span class="syn-kw">"fingerprint"</span>: <span class="syn-str">"a5d81e9467416901..."</span>,
      <span class="syn-kw">"file"</span>: <span class="syn-str">"src/Orders.Domain/Aggregates/Order.cs"</span>,
      <span class="syn-kw">"line"</span>: <span class="syn-num">84</span>,
      <span class="syn-kw">"symbol"</span>: <span class="syn-str">"Order"</span>,
      <span class="syn-kw">"target"</span>: <span class="syn-str">"OrderDbContext"</span>
    }
  ]
}`,violations:[{rule:"RATCHET PASS · 0 net-new violations",target:"2 existing legacy violations matched SHA-256 baseline fingerprints; 0 new violations introduced in PR.",loc:".ce/baselines/SIG-CA-B-001.json (verified in 6.4 ms)",ok:!0}]}};let ue="boundaries";const Te=document.querySelector('#gates [role="tablist"]');if(Te){ee(Te,Q=>{const le=Q.getAttribute("data-gate-preset")||"boundaries",ce=S[le];if(!ce)return;ue=le;const xe=document.getElementById("gateFileLabel"),Ee=document.getElementById("gateYamlArea"),Ne=document.getElementById("gateDescriptionText"),Ge=document.getElementById("gateStatusBadge"),st=document.getElementById("gateViolationsArea");xe&&(xe.textContent=ce.file),Ee&&(Ee.innerHTML=ce.yamlHtml),Ne&&(Ne.textContent=ce.description),Ge&&(Ge.textContent=ce.status,Ge.className=ce.statusOk?"measured ok":"measured bad"),st&&(st.innerHTML=ce.violations.map(te=>`
          <div class="violation">
            <span class="violation-rule ${te.ok?"ok":"bad"}">${ie(te.rule)}</span>
            <span class="violation-target">${ie(te.target)}</span>
            <span class="violation-loc">${ie(te.loc)}</span>
          </div>`).join(""))});const F=document.querySelector("[data-copy-gate]");F&&(F.onclick=()=>{const Q=S[ue];Q&&m(Q.rawYaml,"Gate configuration copied")})}const Ae=document.querySelector('#install [role="tablist"]');if(Ae){const F=document.getElementById("install-cmd"),Q=document.getElementById("install-note");ee(Ae,ce=>{const xe=ce.getAttribute("data-cmd")||"",Ee=ce.getAttribute("data-note")||"";F&&(F.textContent=xe),Q&&(Q.textContent=Ee)});const le=document.querySelector("[data-copy-install]");le&&F&&(le.onclick=()=>{m(F.textContent||"","Install command copied")}),document.querySelectorAll("[data-install-tab]").forEach(ce=>{ce.onclick=()=>{const xe=(ce.getAttribute("data-install-tab")||"").trim().toLowerCase(),Ee=Array.from(Ae.querySelectorAll('[role="tab"]')).find(Ne=>(Ne.textContent||"").trim().toLowerCase()===xe);Ee&&Ee.click()}})}const gt=document.querySelectorAll(".page-home .race");let Me=null;return"IntersectionObserver"in window?(Me=new IntersectionObserver(F=>{F.forEach(Q=>{Q.isIntersecting&&(Q.target.classList.add("in-view"),Me==null||Me.unobserve(Q.target))})},{threshold:.25}),gt.forEach(F=>Me==null?void 0:Me.observe(F))):gt.forEach(F=>F.classList.add("in-view")),()=>{document.removeEventListener("keydown",O),Me&&Me.disconnect()}}const Cu="/",Eu=()=>{ze.useEffect(()=>Tu(),[]);const c=Xa[Cu];return i.jsx("main",{id:"main-content",className:"page-home",dangerouslySetInnerHTML:{__html:c.mainHtml}})},_u=()=>i.jsxs(i.Fragment,{children:[i.jsx("div",{className:"lightbox-modal",id:"lightboxModal",role:"dialog","aria-modal":"true","aria-label":"Architecture Cockpit screenshot preview",children:i.jsx("img",{id:"lightboxImg",src:"/all_services.webp?v=3",alt:"Enlarged CodeExplorer Architecture Cockpit view"})}),i.jsx("div",{className:"toast",id:"toast",role:"status","aria-live":"polite",children:"Copied to clipboard!"})]}),Sd={agnostic:{label:"Agnostic",ext:".cs / .ts / .go",domain:"/Domain/",app:"/Application/",infra:"/Infrastructure/",ui:"/Api/",modPrefix:"Modules/",slicePrefix:"Features/"},dotnet:{label:"C# / .NET",ext:".cs",domain:".Domain/",app:".Application/",infra:".Infrastructure/",ui:".Api/",modPrefix:"src/Modules/",slicePrefix:"Features/"},typescript:{label:"TypeScript",ext:".ts",domain:"src/domain/",app:"src/application/",infra:"src/infrastructure/",ui:"src/controllers/",modPrefix:"packages/",slicePrefix:"src/features/"},go:{label:"Go",ext:".go",domain:"internal/domain/",app:"internal/usecase/",infra:"internal/adapter/repository/",ui:"internal/adapter/http/",modPrefix:"internal/modules/",slicePrefix:"internal/features/"},python:{label:"Python",ext:".py",domain:"/domain/",app:"/use_cases/",infra:"/adapters/orm/",ui:"/routers/",modPrefix:"apps/",slicePrefix:"features/"},java:{label:"Java / Kotlin",ext:".java",domain:"/domain/",app:"/application/",infra:"/infrastructure/",ui:"/web/",modPrefix:"modules/",slicePrefix:"features/"}},ys=[{slug:"clean-architecture",category:"structural",shortName:"Clean Architecture",fileName:"clean-architecture.arch",title:"Clean Architecture (Onion Dependency Rule)",tagline:"All source code dependencies point strictly inward toward pure Domain entities and policies.",coreInvariant:"Inner layers (Domain Core and Application Use Cases) define business rules and abstract ports. They must never know which database engine, ORM, HTTP framework, or message broker sits in the outer rings.",whyItMatters:["When Domain entities and Application use cases stay free of ORM annotations, DbContext references, and HTTP client SDKs, business rules can be tested in milliseconds in memory and evolved independently of database migrations or transport upgrades.","As soon as a single Domain service imports an Infrastructure class (or an API controller bypasses Application use cases to run raw SQL directly), the separation collapses: domain unit tests now require a live database container, and transaction boundaries scatter across controllers."],howItErodes:[{title:"AI Agent Copying a Convenience Helper into Domain",scenario:"When asked to calculate regional tax or validate a subscription limit inside a Domain aggregate, an AI agent searches for existing examples in the repo and imports TaxRateHttpClient or OrderDbContext straight into the Domain layer.",codeExample:`// [VIOLATION: SIG-CA-B-001] Inside src/Orders.Domain/Aggregates/Order.cs
public async Task RecalculateTotalsAsync(OrderDbContext db, TaxRateClient taxClient)
{
    // Domain aggregate couples directly to EF Core DbContext and outbound HTTP client
    var rate = await taxClient.GetRateAsync(this.BillingCountry);
    await db.SaveChangesAsync();
}`},{title:"Controller Bypassing Application Use Cases into SQL / ORM",scenario:"Under deadline pressure, an endpoint handler injects a repository or raw SQL connection directly into a controller action, skipping Application command validation, authorization policies, and domain events.",codeExample:`// [VIOLATION: SIG-CA-B-003] Inside src/Orders.Api/Controllers/OrdersController.cs
[HttpPost("{id}/cancel")]
public async Task<IActionResult> Cancel(Guid id, [FromServices] SqlConnection conn)
{
    // Bypasses CancelOrderCommandHandler and domain invariant checks
    await conn.ExecuteAsync("UPDATE orders SET status = 'cancelled' WHERE id = @id", new { id });
    return Ok();
}`}],whyGraphBeatsLinters:"Project-reference linters only see .csproj or package.json boundaries. In many repositories, layers live in folders within the same project, or leaks occur through transitive method calls and raw SQL queries (Layer 4 :Query and :Table nodes). CodeExplorer traces both AST call edges (-[:CALLS]->) and SQL dataflow (-[:ACCESSED_BY]->) across all five layers.",bestFit:["Long-lived enterprise backends with rich domain invariants and multiple workflows","Systems where business rules must be verified independently of persistence and transport","Brownfield monoliths being untangled with a SHA-256 baseline ratchet"],avoidWhen:["Thin CRUD microservices that only forward JSON payloads to a single database table","Short-lived prototypes or internal admin scripts with no domain logic"],graphLayersUsed:["L2 :Project","L3 :Type & :Function","L4 :Query & :Table"],layers:c=>[{name:"1. Presentation & Delivery (API / gRPC / CLI)",role:"HTTP controllers, GraphQL resolvers, gRPC services, consumer entrypoints",paths:`${c.ui}**`},{name:"2. Infrastructure & Persistence (ORM / SQL / SDKs)",role:"Database repositories, DbContext, external HTTP/RPC clients, broker adapters",paths:`${c.infra}**`},{name:"3. Application Use Cases (Commands / Queries / Ports)",role:"Use-case orchestration, command/query handlers, inbound/outbound port interfaces",paths:`${c.app}**`},{name:"4. Domain Core (Aggregates / Entities / Value Objects)",role:"Pure business invariants, domain events, and specifications (0 outward dependencies)",paths:`${c.domain}**`,core:!0}],edges:[{from:"Presentation",to:"Application Use Cases",allow:!0,code:"ALLOWED"},{from:"Infrastructure",to:"Application & Domain",allow:!0,code:"ALLOWED"},{from:"Domain Core",to:"Infrastructure or Presentation",allow:!1,code:"SIG-CA-B-001",gateId:"SIG-CA-B-001"},{from:"Application",to:"Concrete Infrastructure Adapter",allow:!1,code:"SIG-CA-B-002",gateId:"SIG-CA-B-002"},{from:"Presentation Controller",to:"Direct SQL / ORM Query",allow:!1,code:"SIG-CA-B-003",gateId:"SIG-CA-B-003"}],gates:(c,y)=>[{id:"SIG-CA-B-001",name:"Domain Core Purity",coords:"Module x Boundaries",pattern:"(Domain)-[:DEPENDS_ON|CALLS]->(Application|Infrastructure|Presentation)",severity:"Error",description:"Domain types and functions must never call or depend on Application, Infrastructure, or Presentation layers.",remediation:"Extract an interface (Port) in Domain or Application and inject the implementation from Infrastructure.",target:"{dst.name}",message:"Domain symbol '{src.name}' calls outer-layer symbol '{dst.name}'",query:`MATCH (src:Function)-[:CALLS]->(dst:Function)
  WHERE src.file_path CONTAINS '${c.domain}'
    AND (dst.file_path CONTAINS '${c.infra}' OR dst.file_path CONTAINS '${c.app}' OR dst.file_path CONTAINS '${c.ui}')
  RETURN src, dst`,platform:y,sampleViolation:{file:`src/Orders${c.domain}Aggregates/Order${c.ext.split(" ")[0]}`,line:84,symbol:"Order.RecalculateTotalsAsync",target:"TaxRateHttpClient.GetRateAsync",detail:"Domain aggregate invokes outbound infrastructure HTTP client directly."}},{id:"SIG-CA-B-002",name:"Application Layer Isolation",coords:"Module x Boundaries",pattern:"(Application)-[:DEPENDS_ON|CALLS]->(Infrastructure|Presentation)",severity:"Error",description:"Application use cases orchestrate Domain logic through abstract ports without importing concrete Infrastructure or Delivery adapters.",remediation:"Depend on an Application port interface (e.g. IOrderRepository) rather than the concrete SqlOrderRepository.",target:"{dst.name}",message:"Application use case '{src.name}' depends directly on adapter '{dst.name}'",query:`MATCH (src:Function)-[:CALLS]->(dst:Function)
  WHERE src.file_path CONTAINS '${c.app}'
    AND (dst.file_path CONTAINS '${c.infra}' OR dst.file_path CONTAINS '${c.ui}')
  RETURN src, dst`,platform:y,sampleViolation:{file:`src/Billing${c.app}Commands/CaptureInvoiceHandler${c.ext.split(" ")[0]}`,line:47,symbol:"CaptureInvoiceHandler.Handle",target:"StripeRestAdapter.ChargeCardAsync",detail:"Use-case handler calls concrete Stripe adapter instead of IPaymentGateway port."}},{id:"SIG-CA-B-003",name:"No Delivery-to-Database Bypass",coords:"Method x Boundaries",pattern:"(Endpoint|Controller)-[:CALLS|READS_FROM|WRITES_TO]->(Query|Table)",severity:"Error",description:"Delivery handlers must dispatch through Application use cases rather than issuing SQL or ORM queries directly.",remediation:"Move the database query into an Application query/command handler or repository.",target:"{q.name}",message:"Delivery handler '{fn.name}' executes database query '{q.name}' directly, bypassing Application layer",query:`MATCH (q:Query)-[:ACCESSED_BY]->(fn:Function)
  WHERE fn.file_path CONTAINS '${c.ui}'
  RETURN fn, q`,platform:y,sampleViolation:{file:`src/Orders${c.ui}OrdersController${c.ext.split(" ")[0]}`,line:118,symbol:"OrdersController.CancelOrder",target:"UPDATE orders SET status = ...",detail:"HTTP controller executes SQL UPDATE directly without dispatching CancelOrderCommand."}},{id:"SIG-CA-C-004",name:"Persistence-Ignorant Domain Entities",coords:"Class x Contract",pattern:"(Type {layer:'Domain'}) with ORM or HTTP transport annotations",severity:"Warning",description:"Domain entities should stay free of database table or HTTP serialization decorators.",remediation:"Use separate persistence configurations (e.g. IEntityTypeConfiguration) or DTOs in outer layers.",target:"{t.attributes}",message:"Domain type '{t.name}' carries outer framework annotation '{t.attributes}'",query:`MATCH (t:Type)
  WHERE t.file_path CONTAINS '${c.domain}'
    AND (coalesce(t.attributes, '') CONTAINS 'Table' OR coalesce(t.attributes, '') CONTAINS 'Entity' OR coalesce(t.attributes, '') CONTAINS 'JsonProperty')
  RETURN t`,platform:y,sampleViolation:{file:`src/Catalog${c.domain}Entities/Product${c.ext.split(" ")[0]}`,line:12,symbol:"Product",target:'[Table("catalog_products"), JsonProperty]',detail:"Domain entity is polluted with relational schema and JSON transport attributes."}},{id:"SIG-CA-B-005",name:"Acyclic Project Dependency Graph",coords:"Module x Boundaries",pattern:"(p1:Project)-[:DEPENDS_ON]->(p2:Project)-[:DEPENDS_ON]->(p1)",severity:"Error",description:"Projects must form a strict directed acyclic graph without mutual dependencies.",remediation:"Extract shared contracts or domain events into an inward contracts project to break the cycle.",target:"{p2.name}",message:"Circular project dependency between '{p1.name}' and '{p2.name}'",query:`MATCH (p1:Project)-[:DEPENDS_ON]->(p2:Project)-[:DEPENDS_ON]->(p1)
  WHERE p1.id < p2.id
  RETURN p1, p2`,platform:y,sampleViolation:{file:"src/Orders.Application/Orders.Application.csproj",line:1,symbol:"Orders.Application",target:"Fulfillment.Shared",detail:"Mutual project reference cycle between Orders.Application and Fulfillment.Shared."}}]},{slug:"hexagonal",category:"structural",shortName:"Hexagonal (Ports & Adapters)",fileName:"hexagonal-ports-adapters.arch",title:"Hexagonal Architecture (Ports & Adapters)",tagline:"Driving inbound adapters and driven outbound adapters meet exclusively through explicit Core Port interfaces.",coreInvariant:"A symmetrical boundary separates the Inside (Application & Domain Hexagon + Inbound/Outbound Ports) from the Outside (Driving HTTP/gRPC/Queue adapters and Driven SQL/Redis/SDK adapters). No adapter may ever call another adapter directly.",whyItMatters:["A service often starts with one REST API and one PostgreSQL database, then grows to support gRPC, Kafka consumers, CLI jobs, and third-party webhook callbacks. Hexagonal architecture ensures every entry trigger drives the exact same Inbound Port contract.","By forcing all external I/O behind Outbound Ports implemented by Driven Adapters, you can swap payment gateways, mock external APIs at the port boundary, and prevent vendor SDK types (AWS, Stripe, Twilio) from leaking into core domain models."],howItErodes:[{title:"Driving Adapter Short-Circuiting Directly into a Driven Adapter",scenario:"An HTTP webhook controller or Kafka consumer imports a Postgres repository or S3 client adapter directly instead of invoking an Inbound Port use case, splitting business validation across transport adapters.",codeExample:`// [VIOLATION: SIG-HEX-B-001] Driving HTTP adapter calls Driven Postgres adapter directly
public class StripeWebhookController : ControllerBase
{
    public async Task<IActionResult> Handle(PostgresSubscriptionAdapter repo)
    {
        // Bypasses IHandleSubscriptionRenewalUseCase inbound port
        await repo.MarkRenewedDirectlyAsync(Request.Body);
        return Ok();
    }
}`},{title:"Outbound HTTP / SDK Call Leaking Inside the Hexagon Core",scenario:"Instead of defining an outbound port interface (e.g. FraudScoringPort), a developer instantiates an HttpClient or external SDK call straight inside the application core.",codeExample:`// [VIOLATION: SIG-HEX-B-004] Outbound HTTP call declared inside Hexagon Core
public class CheckoutCoreService
{
    public async Task ApproveAsync(HttpClient http, Order order)
    {
        // Creates Layer 4 :ExternalService node inside /domain/ instead of /adapter/
        var score = await http.PostAsJsonAsync("https://fraud.internal/v1/score", order);
    }
}`}],whyGraphBeatsLinters:"CodeExplorer extracts Layer 3 interface realization edges (-[:IMPLEMENTS]->) and Layer 4 outbound calls (:ExternalService-[:DECLARED_IN]->:File). That means it can verify not just folder imports, but whether every concrete driven repository actually implements a Port interface and whether any outbound network call originates outside the adapter ring.",bestFit:["Services driven by multiple protocols (REST + gRPC + message queue consumers + CLI)","Domains integrating with volatile external APIs (payments, KYC, shipping, LLM providers)"],avoidWhen:["Simple single-protocol services where extra port/adapter indirection adds boilerplate without value"],graphLayersUsed:["L3 :Type-[:IMPLEMENTS]->:Type","L3 :Function-[:CALLS]->:Function","L4 :ExternalService"],layers:c=>[{name:"1. Driving Inbound Adapters (HTTP / gRPC / Consumers)",role:"Translates external requests/messages into Inbound Port calls",paths:`${c.ui}**`},{name:"2. Inbound & Outbound Ports (Hexagon Boundary)",role:"Use-case interfaces (Inbound) and SPI contracts for persistence/messaging (Outbound)",paths:`${c.app}ports/**`,core:!0},{name:"3. Hexagon Core (Domain & Application Logic)",role:"Implements Inbound Ports and orchestrates domain models via Outbound Ports",paths:`${c.domain}**`,core:!0},{name:"4. Driven Outbound Adapters (SQL / Redis / External SDKs)",role:"Concrete implementations of Outbound Ports talking to databases, brokers, and APIs",paths:`${c.infra}**`}],edges:[{from:"Driving Adapter",to:"Inbound Port Interface",allow:!0,code:"ALLOWED"},{from:"Driven Adapter",to:"Implements Outbound Port",allow:!0,code:"ALLOWED"},{from:"Driving Adapter",to:"Driven Adapter (Short-Circuit)",allow:!1,code:"SIG-HEX-B-001",gateId:"SIG-HEX-B-001"},{from:"Hexagon Core",to:"Concrete Driven Adapter",allow:!1,code:"SIG-HEX-B-002",gateId:"SIG-HEX-B-002"}],gates:(c,y)=>[{id:"SIG-HEX-B-001",name:"No Adapter-to-Adapter Short-Circuit",coords:"Method x Boundaries",pattern:"(DrivingAdapter)-[:CALLS]->(DrivenAdapter) bypassing Core Port",severity:"Error",description:"Inbound HTTP/gRPC/CLI adapters must never invoke outbound persistence or external SDK adapters directly.",remediation:"Invoke an Inbound Port use case in the Hexagon Core, which then calls the Outbound Port interface.",target:"{outbound.name}",message:"Inbound adapter '{inbound.name}' bypasses Core Port and calls outbound adapter '{outbound.name}'",query:`MATCH (inbound:Function)-[:CALLS]->(outbound:Function)
  WHERE inbound.file_path CONTAINS '${c.ui}' AND outbound.file_path CONTAINS '${c.infra}'
  RETURN inbound, outbound`,platform:y,sampleViolation:{file:`src/Payments${c.ui}StripeWebhookController${c.ext.split(" ")[0]}`,line:53,symbol:"StripeWebhookController.HandleWebhook",target:"PostgresSubscriptionAdapter.UpdateStatusAsync",detail:"Driving webhook controller bypasses Hexagon Core and calls driven Postgres adapter directly."}},{id:"SIG-HEX-B-002",name:"Hexagon Core Infrastructure Isolation",coords:"Module x Boundaries",pattern:"(Core)-[:CALLS]->(DrivenAdapter|ExternalService)",severity:"Error",description:"Domain and Port definitions inside the hexagon must never call concrete adapter implementations.",remediation:"Define an Outbound Port interface inside the hexagon and invert the dependency.",target:"{adapter.name}",message:"Hexagon core function '{core.name}' calls concrete driven adapter '{adapter.name}'",query:`MATCH (core:Function)-[:CALLS]->(adapter:Function)
  WHERE (core.file_path CONTAINS '${c.domain}' OR core.file_path CONTAINS '${c.app}')
    AND adapter.file_path CONTAINS '${c.infra}'
  RETURN core, adapter`,platform:y,sampleViolation:{file:`src/Checkout${c.domain}CheckoutOrchestrator${c.ext.split(" ")[0]}`,line:79,symbol:"CheckoutOrchestrator.PlaceOrderAsync",target:"KafkaProducerAdapter.PublishRawAsync",detail:"Core orchestrator calls concrete KafkaProducerAdapter instead of OrderEventOutputPort."}},{id:"SIG-HEX-C-003",name:"Driven Repository Implements Port Interface",coords:"Class x Contract",pattern:"Repository or Adapter class without IMPLEMENTS -> Port interface",severity:"Warning",description:"Every concrete outbound repository or client adapter must implement an explicit Port interface.",remediation:"Extract an Outbound Port interface in the Application layer and have the adapter implement it.",target:"PortInterface",message:"Driven adapter '{repo.name}' does not implement an outbound Port interface",query:`MATCH (repo:Type)
  WHERE repo.file_path CONTAINS '${c.infra}' AND repo.name ENDS WITH 'Repository'
    AND coalesce(repo.implements, '') = ''
  RETURN repo`,platform:y,sampleViolation:{file:`src/Inventory${c.infra}WarehouseSqlRepository${c.ext.split(" ")[0]}`,line:14,symbol:"WarehouseSqlRepository",target:"PortInterface",detail:"Concrete repository class does not implement any outbound Port interface."}},{id:"SIG-HEX-B-004",name:"External HTTP Calls Confined to Driven Adapters",coords:"Service x Boundaries",pattern:"(ExternalService)-[:DECLARED_IN]->(File outside Driven Adapters)",severity:"Error",description:"Outbound HTTP/RPC calls must originate strictly from driven adapter modules.",remediation:"Move the HTTP client invocation into a Driven Adapter implementing an Outbound Port.",target:"{es.url}",message:"External service call '{es.name}' is declared outside driven adapters in '{f.path}'",query:`MATCH (es:ExternalService)-[:DECLARED_IN]->(f:File)
  WHERE NOT f.path CONTAINS '${c.infra}'
  RETURN es, f`,platform:y,sampleViolation:{file:`src/Checkout${c.domain}FraudCheckService${c.ext.split(" ")[0]}`,line:38,symbol:"POST https://fraud.internal/v1/score",target:"https://fraud.internal/v1/score",detail:"Outbound HTTP call detected inside Domain Core outside driven adapters."}}]},{slug:"modular-monolith",category:"structural",shortName:"Modular Monolith",fileName:"modular-monolith.arch",title:"Modular Monolith (Strict Module & SQL Table Encapsulation)",tagline:"One deployable unit split into autonomous business modules that share neither internal classes nor database tables.",coreInvariant:"Every business module (Orders, Billing, Inventory, Identity) exposes only a narrow Public Contract (Facades, Commands, Integration Events) and owns its SQL tables exclusively. Cross-module calls into /Internal/ types or direct SQL queries against another module’s tables are forbidden.",whyItMatters:["A Modular Monolith gives teams the operational simplicity of a single deployment (no distributed transactions, network serialization, or Kubernetes service mesh overhead) while preserving clear domain boundaries.",'However, 90% of Modular Monoliths degenerate into a "Big Ball of Mud" because nothing stops Module A from querying or updating Module B’s SQL tables directly. Once two modules share mutable tables, neither can change its schema or scale out independently.'],howItErodes:[{title:"Cross-Module Direct Database Table Write or Join",scenario:"In Case Study 07 and 08 on twentyhq/twenty, when asked to implement an admin or billing feature, the AI agent saw a legacy shortcut in an adjacent service and injected the foreign module’s TypeORM repository directly to query/mutate its table instead of calling the owning module’s public service.",codeExample:`// [VIOLATION: SIG-MM-B-002] Billing module mutates Orders module table directly
public class InvoiceSettlementHandler
{
    public async Task SettleAsync(DbConnection db, Guid orderId)
    {
        // Table 'purchase_orders' is owned by the Orders module!
        await db.ExecuteAsync("UPDATE purchase_orders SET billing_settled = true WHERE id = @orderId");
    }
}`},{title:"Calling Another Module’s Internal Domain Entities or Repositories",scenario:"When modules live in the same repository, IDE auto-import happily imports Orders.Internal.OrderPricingEngine inside Billing, bypassing Orders.Contracts.",codeExample:`// [VIOLATION: SIG-MM-B-001] Cross-module call into /Internal/ namespace
using Modules.Orders.Internal.Domain; // Forbidden: must use Modules.Orders.Contracts

public class BillingDiscountCalculator
{
    public Money Apply(OrderInternalAggregate order) => order.ComputeRawMargin();
}`}],whyGraphBeatsLinters:"Import linters (eslint, NetArchTest, ArchUnit) cannot parse SQL strings or trace which module owns which database table. CodeExplorer builds Layer 4 :Table and :Query nodes with -[:READS_FROM]->, -[:WRITES_TO]->, and -[:OWNS]-> edges, catching cross-module table access even when done via raw SQL or Dapper/TypeORM repositories.",bestFit:["Product engineering teams that want strict Bounded Context isolation without microservice ops","Monoliths preparing to extract 1 or 2 high-load modules into standalone services later"],avoidWhen:["Subsystems require completely different runtimes or independent scaling / blast-radius isolation"],graphLayersUsed:["L2 :Project","L3 :Function-[:CALLS]->:Function","L4 :Query-[:READS_FROM|WRITES_TO]->:Table"],layers:c=>[{name:"1. Module Public Contracts (Facades / Commands / Events)",role:"The ONLY legal entry surface for other modules in the monolith",paths:`${c.modPrefix}*/Contracts/**`,core:!0},{name:"2. Module A Internals (Orders: Handlers, Domain, Persistence)",role:"Encapsulated domain model and repositories private to Orders",paths:`${c.modPrefix}Orders/Internal/**`},{name:"3. Module B Internals (Billing: Handlers, Domain, Persistence)",role:"Encapsulated domain model and repositories private to Billing",paths:`${c.modPrefix}Billing/Internal/**`},{name:"4. Module-Owned SQL Tables (orders_*, billing_*)",role:"Each SQL table has a single owning module for writes and reads",paths:"Layer 4 :Table ownership boundary"}],edges:[{from:"Module A",to:"Module B Public Contracts",allow:!0,code:"ALLOWED"},{from:"Module A",to:"Module A Owned SQL Tables",allow:!0,code:"ALLOWED"},{from:"Module A",to:"Module B Internal Types",allow:!1,code:"SIG-MM-B-001",gateId:"SIG-MM-B-001"},{from:"Module A",to:"Module B Owned SQL Tables",allow:!1,code:"SIG-MM-B-002",gateId:"SIG-MM-B-002"}],gates:(c,y)=>[{id:"SIG-MM-B-001",name:"No Cross-Module Internal Symbol Calls",coords:"Module x Boundaries",pattern:"(ModuleA)-[:CALLS]->(ModuleB/Internal) bypassing Contracts",severity:"Error",description:"Modules may only invoke another module through its Contracts or Public API namespace.",remediation:"Expose the required operation on the target module’s Public Contract facade or publish an integration event.",target:"{callee.name}",message:"Cross-module encapsulation breach: '{caller.project_name}' calls internal symbol '{callee.name}'",query:`MATCH (caller:Function)-[:CALLS]->(callee:Function)
  WHERE caller.project_name <> callee.project_name
    AND callee.file_path CONTAINS '${c.modPrefix}'
    AND (callee.file_path CONTAINS '/Internal/' OR callee.file_path CONTAINS '/Domain/' OR callee.file_path CONTAINS '/Persistence/')
  RETURN caller, callee`,platform:y,sampleViolation:{file:`${c.modPrefix}Billing/Internal/InvoiceService${c.ext.split(" ")[0]}`,line:64,symbol:"InvoiceService.GenerateAsync",target:"Orders.Internal.OrderPricingRepository.GetCostBreakdown",detail:"Billing module bypasses Orders.Contracts and calls internal OrderPricingRepository."}},{id:"SIG-MM-B-002",name:"Cross-Module Database Table Write Shield",coords:"Service x Boundaries",pattern:"(Two distinct Modules)<-[:DECLARED_IN]-(Query)-[:WRITES_TO]->(Shared Table)",severity:"Error",description:"Each database table must have a single owning module responsible for mutations.",remediation:"Send a Command or publish an Integration Event to the module that owns the table.",target:"{t.name}",message:"Table '{t.name}' is mutated by multiple modules: '{f1.project_name}' and '{f2.project_name}'",query:`MATCH (q1:Query)-[:WRITES_TO]->(t:Table)<-[:WRITES_TO]-(q2:Query)
  MATCH (q1)-[:ACCESSED_BY]->(f1:Function), (q2)-[:ACCESSED_BY]->(f2:Function)
  WHERE f1.project_name < f2.project_name
  RETURN f1, t, f2`,platform:y,sampleViolation:{file:`${c.modPrefix}Billing/Internal/SettlementWriter${c.ext.split(" ")[0]}`,line:92,symbol:"Modules.Billing",target:"purchase_orders (also written by Modules.Orders)",detail:"Table purchase_orders is written directly by both Modules.Orders and Modules.Billing."}},{id:"SIG-MM-B-003",name:"No Cross-Module Direct SQL Table Reads",coords:"Service x Boundaries",pattern:"(ModuleA Query)-[:READS_FROM]->(Table owned/written by ModuleB)",severity:"Warning",description:"Modules should read foreign module data via query facades or local read projections instead of direct SQL joins.",remediation:"Query the owning module’s public contract facade or maintain an event-driven local projection.",target:"{t.name}",message:"Module '{fr.project_name}' reads table '{t.name}' owned by module '{fw.project_name}'",query:`MATCH (qw:Query)-[:WRITES_TO]->(t:Table)<-[:READS_FROM]-(qr:Query)
  MATCH (qw)-[:ACCESSED_BY]->(fw:Function), (qr)-[:ACCESSED_BY]->(fr:Function)
  WHERE fw.project_name <> fr.project_name
  RETURN fr, t, fw`,platform:y,sampleViolation:{file:`${c.modPrefix}Shipping/Internal/ShipmentPlanner${c.ext.split(" ")[0]}`,line:41,symbol:"ShipmentPlanner.LoadCustomerTier",target:"customer_subscriptions (owned by Modules.Billing)",detail:"Shipping module executes SELECT against customer_subscriptions table owned by Billing."}},{id:"SIG-MM-B-004",name:"Shared Kernel Purity",coords:"Module x Boundaries",pattern:"(SharedKernel)-[:DEPENDS_ON|CALLS]->(BusinessModule)",severity:"Error",description:"Shared building blocks must never depend back on any concrete business module.",remediation:"Keep SharedKernel strictly generic; move domain-specific types into the owning business module.",target:"{pMod.name}",message:"Shared kernel '{pShared.name}' depends on business module '{pMod.name}'",query:`MATCH (pShared:Project)-[:DEPENDS_ON]->(pMod:Project)
  WHERE (pShared.name CONTAINS 'Shared' OR pShared.name CONTAINS 'Common' OR pShared.name CONTAINS 'BuildingBlocks')
    AND pMod.path CONTAINS '${c.modPrefix}'
  RETURN pShared, pMod`,platform:y,sampleViolation:{file:"src/BuildingBlocks.Common/BuildingBlocks.Common.csproj",line:1,symbol:"BuildingBlocks.Common",target:"Modules.Identity",detail:"Shared kernel project references concrete business module Modules.Identity."}},{id:"SIG-MM-B-005",name:"Acyclic Inter-Module Contracts",coords:"Module x Boundaries",pattern:"(ModA)-[:DEPENDS_ON]->(ModB)-[:DEPENDS_ON]->(ModA)",severity:"Error",description:"Module contract dependencies must remain strictly acyclic.",remediation:"Decouple one direction of the interaction using an asynchronous Integration Event.",target:"{m2.name}",message:"Bidirectional coupling between modules '{m1.name}' and '{m2.name}'",query:`MATCH (m1:Project)-[:DEPENDS_ON]->(m2:Project)-[:DEPENDS_ON]->(m1)
  WHERE m1.id < m2.id
  RETURN m1, m2`,platform:y,sampleViolation:{file:`${c.modPrefix}Orders/Orders.Contracts.csproj`,line:1,symbol:"Modules.Orders.Contracts",target:"Modules.Inventory.Contracts",detail:"Bidirectional contract dependency cycle between Orders and Inventory."}}]},{slug:"vertical-slice",category:"structural",shortName:"Vertical Slice",fileName:"vertical-slice.arch",title:"Vertical Slice Architecture (Zero Lateral Feature Coupling)",tagline:"Organize code around self-contained feature slices (Request -> Handler -> Storage) that never couple laterally.",coreInvariant:"Minimize coupling between features and maximize cohesion within a single feature. Each slice (e.g. Features/Orders/CreateOrder, Features/Orders/CancelOrder) owns its request contract, validation, handler, and data query, and must never import DTOs or handlers from a sibling slice.",whyItMatters:["In traditional layered architectures, adding or changing one endpoint requires editing 6 horizontal folders (Controller, Service, Interface, Repository, DTO, Mapper) where shared abstractions create unintended blast radius across unrelated features.","In Vertical Slice Architecture, changing CreateOrder touches only Features/Orders/CreateOrder. New engineers and AI coding agents can understand and modify a feature by reading a single folder—provided sibling slices stay 100% decoupled."],howItErodes:[{title:"AI Agent Reusing a Sibling Slice’s Request Validator or Helper",scenario:"When implementing Features/Orders/CloneOrder, an AI agent finds a convenient helper or response DTO inside Features/Orders/CreateOrder and imports it directly, silently coupling the two slices.",codeExample:`// [VIOLATION: SIG-VSA-B-001] Lateral call from CloneOrder slice into CreateOrder slice
namespace Features.Orders.CloneOrder;
using Features.Orders.CreateOrder; // Forbidden lateral slice coupling!

public class CloneOrderHandler
{
    public Task Handle(CloneOrderCommand cmd) => CreateOrderTaxHelper.ApplyAsync(cmd);
}`}],whyGraphBeatsLinters:"Because all slices live inside the same compilation project (e.g. Features/Orders/CreateOrder and Features/Orders/CancelOrder), compiler project boundaries cannot isolate them. CodeExplorer compares path segments on every Layer 3 -[:CALLS]-> edge to block lateral slice-to-slice dependencies automatically.",bestFit:["Feature-velocity product applications and MediatR / CQRS request-response APIs","Teams where each ticket maps to an isolated user story or API endpoint"],avoidWhen:["Deeply algorithmic engines (compilers, physics, trading matchers) with minimal endpoint surface"],graphLayersUsed:["L1 :Folder Slice","L3 :Function-[:CALLS]->:Function","L3 :Type"],layers:c=>[{name:"Slice A: CreateOrder (Endpoint + Command + Validator + SQL)",role:"Self-contained vertical feature slice for order creation",paths:`${c.slicePrefix}Orders/CreateOrder/**`},{name:"Slice B: CancelOrder (Endpoint + Command + Validator + SQL)",role:"Self-contained vertical feature slice for order cancellation",paths:`${c.slicePrefix}Orders/CancelOrder/**`},{name:"Slice C: IssueInvoice (Endpoint + Command + Validator + SQL)",role:"Self-contained vertical feature slice for invoicing",paths:`${c.slicePrefix}Billing/IssueInvoice/**`},{name:"Shared Domain & Infrastructure Primitives (Inward Only)",role:"Pure domain entities, auth context, and low-level DB session factory",paths:"Shared/**, Domain/**",core:!0}],edges:[{from:"Feature Slice A",to:"Shared Domain Primitives",allow:!0,code:"ALLOWED"},{from:"Feature Slice A",to:"Feature Slice B (Lateral Call)",allow:!1,code:"SIG-VSA-B-001",gateId:"SIG-VSA-B-001"},{from:"Shared Primitives",to:"Any Feature Slice",allow:!1,code:"SIG-VSA-B-002",gateId:"SIG-VSA-B-002"}],gates:(c,y)=>[{id:"SIG-VSA-B-001",name:"Zero Lateral Feature-to-Feature Calls",coords:"Module x Boundaries",pattern:"(Features/SliceA)-[:CALLS]->(Features/SliceB)",severity:"Error",description:"Feature slices must remain independent and never directly call handlers, DTOs, or helpers in sibling slices.",remediation:"If logic is genuinely domain-wide, promote it to Domain/ or Shared/; otherwise keep slice-specific copies.",target:"{b.name}",message:"Feature slice function '{a.name}' couples laterally to sibling slice symbol '{b.name}'",query:`MATCH (a:Function)-[:CALLS]->(b:Function)
  WHERE a.file_path CONTAINS '${c.slicePrefix}' AND b.file_path CONTAINS '${c.slicePrefix}'
    AND split(a.file_path, '/')[2] <> split(b.file_path, '/')[2]
  RETURN a, b`,platform:y,sampleViolation:{file:`${c.slicePrefix}Orders/CloneOrder/CloneOrderHandler${c.ext.split(" ")[0]}`,line:34,symbol:"CloneOrderHandler.Handle",target:"CreateOrderValidator.ValidateLineItems",detail:"CloneOrder slice calls CreateOrderValidator declared in sibling CreateOrder slice."}},{id:"SIG-VSA-B-002",name:"Shared Primitives Never Call Feature Slices",coords:"Module x Boundaries",pattern:"(Shared|Common|Domain)-[:CALLS]->(Features/*)",severity:"Error",description:"Shared infrastructure and domain primitives must never depend upward on specific feature slices.",remediation:"Invert the dependency or move the feature-specific logic back into its owning slice.",target:"{feat.name}",message:"Shared symbol '{sh.name}' depends upward on feature slice '{feat.name}'",query:`MATCH (sh:Function)-[:CALLS]->(feat:Function)
  WHERE NOT sh.file_path CONTAINS '${c.slicePrefix}' AND feat.file_path CONTAINS '${c.slicePrefix}'
    AND (sh.file_path CONTAINS 'Shared' OR sh.file_path CONTAINS 'Common' OR sh.file_path CONTAINS 'Domain')
  RETURN sh, feat`,platform:y,sampleViolation:{file:`src/Shared/Pipeline/AuditBehavior${c.ext.split(" ")[0]}`,line:51,symbol:"AuditBehavior.FormatPayload",target:"CreateOrderResponse.ToAuditSummary",detail:"Shared pipeline behavior imports type from Features/Orders/CreateOrder."}},{id:"SIG-VSA-R-003",name:"Single-Responsibility Slice Handler Size",coords:"Method x Resources",pattern:"Slice Handler method exceeding 150 LOC",severity:"Warning",description:"Keep vertical slice handlers concise by pushing complex business invariants into pure domain methods.",remediation:"Move domain state transitions onto the Domain Entity and keep the slice handler focused on I/O orchestration.",target:"{fn.loc} LOC",message:"Slice handler '{fn.name}' exceeds 150 LOC ceiling ({fn.loc} LOC)",query:`MATCH (fn:Function)
  WHERE fn.file_path CONTAINS '${c.slicePrefix}' AND coalesce(fn.loc, 0) > 150
  RETURN fn`,platform:y,sampleViolation:{file:`${c.slicePrefix}Checkout/SubmitOrder/SubmitOrderHandler${c.ext.split(" ")[0]}`,line:22,symbol:"SubmitOrderHandler.Handle",target:"214 LOC",detail:"Slice handler grew to 214 lines by inlining pricing and inventory allocation rules."}},{id:"SIG-VSA-C-004",name:"No Bloated Generic Repository in Vertical Slices",coords:"Class x Contract",pattern:"Generic Repository class (>15 methods) shared across slices",severity:"Warning",description:"Vertical slices favor direct query/command access over giant shared repository classes that couple all slices.",remediation:"Execute focused queries directly inside each slice or split the god-repository by aggregate.",target:"{methods} methods",message:"Shared repository '{t.name}' accumulates {methods} methods across slices",query:`MATCH (t:Type)-[:HAS_METHOD]->(m:Function)
  WHERE t.name ENDS WITH 'Repository'
  WITH t, count(m) AS methods WHERE methods > 15
  RETURN t, methods`,platform:y,sampleViolation:{file:`src/Shared/Persistence/OrderRepository${c.ext.split(" ")[0]}`,line:10,symbol:"OrderRepository",target:"28 methods",detail:"OrderRepository has accumulated 28 slice-specific query methods, becoming a central coupling bottleneck."}}]},{slug:"feature-sliced-design",category:"structural",shortName:"Feature-Sliced Design",fileName:"feature-sliced-design.arch",title:"Feature-Sliced Design (FSD Frontend Hierarchy)",tagline:"Strict unidirectional frontend hierarchy: app -> pages -> widgets -> features -> entities -> shared.",coreInvariant:"A module on layer N in a frontend codebase may only import from layers strictly below it (N-1 .. shared), and two slices on the same layer (e.g. features/auth and features/checkout) may never cross-import each other.",whyItMatters:['Large React, Next.js, and Vue codebases notoriously rot into circular component graphs where a "reusable" card in entities/user imports a modal from features/edit-profile, which imports a layout from widgets/header.',"Enforcing the FSD hierarchy guarantees that entities/ and shared/ remain 100% portable and side-effect free, while composition happens strictly upward in widgets/ and pages/."],howItErodes:[{title:"Entity Component Importing a Feature Action Button",scenario:'To render an "Add to Cart" button inside a ProductCard in src/entities/product, an engineer or AI agent imports AddToCartButton from src/features/cart—violating the downward FSD rule.',codeExample:`// [VIOLATION: SIG-FSD-B-001] Upward import from entities/ into features/
// File: src/entities/product/ui/ProductCard.tsx
import { AddToCartButton } from '@/features/cart/ui/AddToCartButton'; // Forbidden!
// Fix: Accept an action slot (renderAction / children) and compose in widgets/ProductCatalog`}],whyGraphBeatsLinters:"CodeExplorer resolves TypeScript path aliases (@/features/*, ~/*), barrel re-exports (index.ts), and actual function/component invocation edges (-[:CALLS]->) alongside Layer 4 outbound API calls (:ExternalService) so domain API endpoints cannot leak into src/shared.",bestFit:["Medium-to-large React, Next.js, Vue, or Angular applications with multiple product squads"],avoidWhen:["Small marketing sites or single-purpose micro-frontends with <20 components"],graphLayersUsed:["L1 :File & :Folder","L3 :Function-[:CALLS]->:Function","L4 :ExternalService"],layers:()=>[{name:"1. app & pages (Routing, Providers, Full Route Views)",role:"Top-level application shell and route pages composing widgets and features",paths:"src/app/**, src/pages/**"},{name:"2. widgets (Composite Page Blocks)",role:"Self-contained UI blocks assembling entities and interactive features",paths:"src/widgets/**"},{name:"3. features (User Interactions & Business Actions)",role:"User-facing actions with business value (AddToCart, AuthLogin, FilterOrders)",paths:"src/features/**"},{name:"4. entities & shared (Domain Models & Reusable UI Kit)",role:"Business data entities (User, Order) and domain-agnostic design system / utilities",paths:"src/entities/**, src/shared/**",core:!0}],edges:[{from:"pages & widgets",to:"features, entities, shared",allow:!0,code:"ALLOWED"},{from:"entities or shared",to:"features / widgets / pages",allow:!1,code:"SIG-FSD-B-001",gateId:"SIG-FSD-B-001"},{from:"features/SliceA",to:"features/SliceB (Lateral)",allow:!1,code:"SIG-FSD-B-002",gateId:"SIG-FSD-B-002"}],gates:(c,y)=>{const m=y==="agnostic"?"typescript":y;return[{id:"SIG-FSD-B-001",name:"No Upward Layer Dependencies in FSD",coords:"Module x Boundaries",pattern:"(shared|entities)-[:CALLS]->(features|widgets|pages|app)",severity:"Error",description:"Lower FSD layers (shared, entities) must never reference higher layers (features, widgets, pages, app).",remediation:"Pass higher-layer components down via React slots/children or render props from a widget or page.",target:"{high.file_path}",message:"Upward FSD layer violation: '{low.file_path}' calls '{high.file_path}'",query:`MATCH (low:Function)-[:CALLS]->(high:Function)
  WHERE (low.file_path CONTAINS 'src/shared/' OR low.file_path CONTAINS 'src/entities/')
    AND (high.file_path CONTAINS 'src/features/' OR high.file_path CONTAINS 'src/widgets/' OR high.file_path CONTAINS 'src/pages/' OR high.file_path CONTAINS 'src/app/')
  RETURN low, high`,platform:m,sampleViolation:{file:"src/entities/product/ui/ProductCard.tsx",line:27,symbol:"ProductCard",target:"src/features/cart/ui/AddToCartButton.tsx",detail:"Entity component ProductCard imports and renders feature component AddToCartButton."}},{id:"SIG-FSD-B-002",name:"No Cross-Imports Within Same FSD Layer",coords:"Module x Boundaries",pattern:"(src/features/Auth)-[:CALLS]->(src/features/Checkout)",severity:"Error",description:"Slices on the same FSD layer (features or entities) must not couple horizontally; compose them in widgets or pages.",remediation:"Lift the shared state or composition up to a widget in src/widgets/ or down to src/entities/.",target:"{b.file_path}",message:"Horizontal FSD slice coupling between '{a.file_path}' and '{b.file_path}'",query:`MATCH (a:Function)-[:CALLS]->(b:Function)
  WHERE a.file_path CONTAINS 'src/features/' AND b.file_path CONTAINS 'src/features/'
    AND split(a.file_path, '/')[2] <> split(b.file_path, '/')[2]
  RETURN a, b`,platform:m,sampleViolation:{file:"src/features/checkout/model/useCheckoutSubmit.ts",line:19,symbol:"useCheckoutSubmit",target:"src/features/promo-code/model/validatePromo.ts",detail:"Feature slice features/checkout directly calls sibling feature slice features/promo-code."}},{id:"SIG-FSD-B-003",name:"Features Must Not Depend on Widgets or Pages",coords:"Module x Boundaries",pattern:"(src/features/*)-[:CALLS]->(src/widgets/* | src/pages/*)",severity:"Error",description:"Features sit below widgets and pages and must never call upward into composite page blocks.",remediation:"Extract the reusable primitive into src/entities/ or src/shared/ui/.",target:"{up.file_path}",message:"Feature '{f.name}' calls upward FSD layer '{up.file_path}'",query:`MATCH (f:Function)-[:CALLS]->(up:Function)
  WHERE f.file_path CONTAINS 'src/features/'
    AND (up.file_path CONTAINS 'src/widgets/' OR up.file_path CONTAINS 'src/pages/')
  RETURN f, up`,platform:m,sampleViolation:{file:"src/features/search/ui/QuickSearchModal.tsx",line:42,symbol:"QuickSearchModal",target:"src/widgets/header/model/useHeaderState.ts",detail:"Feature component reaches upward into widget state hook useHeaderState."}},{id:"SIG-FSD-C-004",name:"Shared Layer Business-Entity Agnosticism",coords:"Module x Contract",pattern:"src/shared/** referencing domain API endpoints directly",severity:"Warning",description:"src/shared should provide generic UI/lib primitives rather than domain-specific API calls.",remediation:"Move domain-specific endpoint requests to src/entities/<domain>/api/ or src/features/<feature>/api/.",target:"{es.url}",message:"Domain network call '{es.name}' leaked into generic src/shared layer ('{f.path}')",query:`MATCH (es:ExternalService)-[:DECLARED_IN]->(f:File)
  WHERE f.path CONTAINS 'src/shared/' AND NOT f.path CONTAINS 'src/shared/api/'
  RETURN es, f`,platform:m,sampleViolation:{file:"src/shared/ui/DataTable/DataTable.tsx",line:88,symbol:"GET /api/v1/billing/invoices",target:"/api/v1/billing/invoices",detail:"Generic UI component in src/shared/ui fetches a domain-specific billing endpoint directly."}}]}},{slug:"microservices-isolation",category:"structural",shortName:"Shared-Nothing Microservices",fileName:"microservices-isolation.arch",title:"Shared-Nothing Microservices (Database & Sync Cycle Guard)",tagline:"Every microservice owns its database tables exclusively and avoids synchronous distributed call cycles.",coreInvariant:"Two distinct deployable services (:Service / :App) must never read or write the same database :Table, must never import each other’s source projects directly, and must never form a synchronous HTTP/gRPC call cycle.",whyItMatters:['A "distributed monolith" is the worst of both worlds: you pay the full latency, operational complexity, and partial-failure cost of microservices, but you cannot deploy Service A without breaking Service B because both services query and mutate the same PostgreSQL tables.','Furthermore, synchronous HTTP/gRPC cycles (Service A -> Service B -> Service A) or sequential outbound RPC calls inside a loop (:Scope {kind: "loop"}) cause cascading thread-pool exhaustion during traffic spikes.'],howItErodes:[{title:"Two Polyglot Microservices Accessing the Same SQL Table",scenario:"A Go worker and a TypeScript NestJS API sit in the same monorepo (or multi-repo workspace). Instead of calling the API or consuming a Kafka topic, the Go worker runs a direct SELECT/UPDATE against the users_ledger table.",codeExample:`// [VIOLATION: SIG-MS-B-001] Go worker and TS service both access table 'users_ledger'
// Go worker (services/settlement-worker/store.go):
db.ExecContext(ctx, "UPDATE users_ledger SET balance = balance - $1 WHERE user_id = $2", amt, uid)
// TS service (services/ledger-api/src/ledger.repository.ts):
await this.repo.save(UsersLedgerEntity); // Shared database anti-pattern!`},{title:"N+1 Outbound HTTP / gRPC Call Inside a Loop Scope",scenario:"To enrich a list of 100 orders with customer profiles, an endpoint iterates over the orders in a loop and awaits an outbound HTTP call on each iteration instead of calling a batch endpoint.",codeExample:`// [VIOLATION: SIG-MS-R-004] Outbound RPC inside a Layer 3 Loop Scope
foreach (var order in orders) // Layer 3 :Scope { kind: 'loop', loop_depth: 1 }
{
    // Sequential O(N) network waterfall across services
    order.Customer = await _customerHttpClient.GetProfileAsync(order.CustomerId);
}`}],whyGraphBeatsLinters:"No single-language linter can see across a Go service, a .NET service, a Python FastAPI service, and a PostgreSQL schema at the same time. CodeExplorer indexes all 80 languages and formats into one graph, linking polyglot services to shared :Table nodes, :Topic brokers, and Layer 3 :Scope loop blocks.",bestFit:["Polyglot microservice monorepos and multi-repo enterprise workspaces","Distributed systems enforcing strict database-per-service ownership"],avoidWhen:["Single-service monoliths intentionally sharing a unified relational schema"],graphLayersUsed:['L3 :Scope {kind:"loop"}',"L4 :Service, :Table & :ExternalService","L5 :SERVICE_CALL"],layers:()=>[{name:"1. Edge API Gateway / BFF",role:"Routes external traffic and aggregates read views via non-blocking fan-out",paths:"services/gateway/**, apps/bff/**"},{name:"2. Autonomous Microservices (Orders, Payments, Inventory)",role:"Independently deployable services with zero cross-service code imports",paths:"services/*/**",core:!0},{name:"3. Async Event Broker (Kafka / RabbitMQ / PubSub Topics)",role:"Decoupled event choreography and eventual consistency contracts",paths:"Layer 4 :Topic contracts"},{name:"4. Isolated Per-Service Databases",role:"Strict 1-to-1 ownership between a microservice and its SQL tables",paths:"Layer 4 :Table & :Database"}],edges:[{from:"Service A",to:"Broker Topic -> Service B",allow:!0,code:"ALLOWED"},{from:"Service A",to:"Service A Dedicated Tables",allow:!0,code:"ALLOWED"},{from:"Service A & Service B",to:"Same SQL Table (Shared DB)",allow:!1,code:"SIG-MS-B-001",gateId:"SIG-MS-B-001"},{from:"Service A -> Service B",to:"Service A (Sync RPC Cycle)",allow:!1,code:"SIG-MS-B-002",gateId:"SIG-MS-B-002"}],gates:(c,y)=>[{id:"SIG-MS-B-001",name:"Shared-Database Integration Anti-Pattern",coords:"System x Boundaries",pattern:"(ServiceA) and (ServiceB) both READS_FROM or WRITES_TO (Table)",severity:"Error",description:"No database table may be accessed directly by more than one microservice.",remediation:"Route cross-service data access through an API contract or replicate state via broker events.",target:"{t.name}",message:"Shared database coupling on table '{t.name}' between '{f1.project_name}' and '{f2.project_name}'",query:`MATCH (q1:Query)-[:READS_FROM|WRITES_TO]->(t:Table)<-[:READS_FROM|WRITES_TO]-(q2:Query)
  MATCH (q1)-[:ACCESSED_BY]->(f1:Function), (q2)-[:ACCESSED_BY]->(f2:Function)
  WHERE f1.project_name < f2.project_name
  RETURN f1, t, f2`,platform:y,sampleViolation:{file:"services/settlement-worker/internal/store/ledger.go",line:74,symbol:"settlement-worker & ledger-api",target:"users_ledger",detail:"Table users_ledger is directly queried/mutated by both settlement-worker (Go) and ledger-api (TS)."}},{id:"SIG-MS-B-002",name:"Distributed Synchronous Call Cycle Shield",coords:"System x Boundaries",pattern:"(SvcA)-[:SERVICE_CALL]->(SvcB)-[:SERVICE_CALL]->(SvcA)",severity:"Error",description:"Synchronous HTTP/gRPC service-to-service calls must never form distributed cycles.",remediation:"Break the synchronous cycle by converting one direction into an asynchronous event publication.",target:"{b.name}",message:"Distributed synchronous call cycle between '{a.name}' and '{b.name}'",query:`MATCH (a:App)-[:SERVICE_CALL]->(b:App)-[:SERVICE_CALL]->(a)
  WHERE a.id < b.id
  RETURN a, b`,platform:y,sampleViolation:{file:"services/orders-api/Clients/InventoryGrpcClient.cs",line:42,symbol:"orders-api",target:"inventory-api",detail:"Synchronous RPC cycle: orders-api -> inventory-api -> orders-api."}},{id:"SIG-MS-B-003",name:"No Direct Cross-Service Source Code Imports",coords:"Service x Boundaries",pattern:"(ServiceA:App)-[:DEPENDS_ON]->(ServiceB:App)",severity:"Error",description:"Deployable microservices may depend on shared libraries, never directly on another deployable service.",remediation:"Extract shared DTOs or proto contracts into a dedicated contracts library.",target:"{p2.name}",message:"Deployable service '{p1.name}' directly imports deployable service '{p2.name}'",query:`MATCH (s1:App)-[:IMPLEMENTED_BY]->(p1:Project)-[:DEPENDS_ON]->(p2:Project)<-[:IMPLEMENTED_BY]-(s2:App)
  WHERE p1.id <> p2.id
  RETURN p1, p2`,platform:y,sampleViolation:{file:"services/billing-worker/billing-worker.csproj",line:1,symbol:"billing-worker",target:"orders-api",detail:"Deployable worker billing-worker directly references executable service orders-api."}},{id:"SIG-MS-R-004",name:"N+1 Synchronous HTTP Call Inside Loop Scope",coords:"Method x Resources",pattern:'(Function)-[:DECLARES]->(Scope {kind:"loop"}) with outbound ExternalService call',severity:"Warning",description:"Avoid sequential cross-service HTTP/RPC calls inside loops; prefer batch endpoints or bounded concurrency.",remediation:"Replace the per-item RPC call inside the loop with a batch endpoint request outside the loop.",target:"{es.name}",message:"Outbound RPC call '{es.name}' in '{fn.name}' executes inside a loop scope",query:`MATCH (fn:Function)-[:DECLARES]->(s:Scope {kind: 'loop'}),
        (fn)-[:CALLS]->(es:ExternalService)
  RETURN fn, s, es`,platform:y,sampleViolation:{file:"services/orders-bff/Handlers/OrderFeedHandler.cs",line:68,symbol:"OrderFeedHandler.EnrichOrdersAsync",target:"GET http://customer-service/api/v1/profiles/{id}",detail:"Sequential outbound HTTP call executed inside foreach loop (loop_depth=1, await_count=1)."}}]},{slug:"cqrs-read-write",category:"runtime",shortName:"CQRS Read/Write Separation",fileName:"cqrs-read-write.arch",title:"CQRS Read/Write Separation (Zero Hidden Read-Path Mutations)",tagline:"Queries and HTTP GET endpoints return data without mutating SQL tables, publishing events, or invoking commands.",coreInvariant:'Every function handling a CQRS Query (-[:HANDLES_QUERY]->:Message) or serving an HTTP GET (:Endpoint {http_method: "GET"}) must be 100% side-effect free across its entire transitive call chain (*0..5 hops): zero -[:WRITES_TO]->(:Table), zero -[:PUBLISHES]->(:Topic), and zero calls to command handlers.',whyItMatters:["CQRS promises that read paths can be safely retried, cached, routed to read replicas, or called in parallel without altering system state.","In Case Study 10 across open-source CQRS repositories, CodeExplorer uncovered real production bugs where a QueryHandler (FindPublicInvoiceQuery) secretly updated a viewed timestamp in SQL, and an HTTP GET endpoint (GET /wallet/me) lazily inserted a new Wallet row—breaking read-replica routing and idempotency."],howItErodes:[{title:"Lazy Auto-Creation or Audit Counter Update Inside a QueryHandler",scenario:"A developer wants to record that an invoice was viewed or auto-initialize a missing user wallet during a GET request, adding a database write 3 hops deep inside a helper called by a QueryHandler.",codeExample:`// [VIOLATION: SIG-CQRS-001 & SIG-CQRS-003] Found in real OSS benchmarks (Case Study 10)
public class FindPublicInvoiceQueryHandler : IQueryHandler<FindPublicInvoiceQuery, InvoiceDto>
{
    public async Task<InvoiceDto> Handle(FindPublicInvoiceQuery query)
    {
        var invoice = await _repo.GetByTokenAsync(query.Token);
        await _repo.MarkViewedAsync(invoice.Id); // Transitive WRITES_TO table 'invoices'!
        return invoice.ToDto();
    }
}`}],whyGraphBeatsLinters:"ArchUnit and NetArchTest can check whether a class named *QueryHandler* resides in the Queries namespace, but they cannot trace 4 hops through DI interfaces to see if a helper method executes an EF Core SaveChanges, TypeORM save(), or SQL INSERT/UPDATE/DELETE. CodeExplorer’s transitive graph query catches it in <5 ms.",bestFit:["MediatR (.NET), @nestjs/cqrs (TypeScript), Spring CQRS, and Axon systems","APIs routing GET queries to PostgreSQL/MySQL read replicas or HTTP caches"],avoidWhen:["Legacy RPC APIs where GET endpoints intentionally mutate state and cannot be refactored yet (use ratchet baseline first)"],graphLayersUsed:["L3 :Function-[:CALLS*0..5]->:Function","L4 :Endpoint, :Message & :Table","L5 :HANDLES_QUERY & :HANDLES_COMMAND"],layers:()=>[{name:"1. Query Ingress (HTTP GET Endpoints & CQRS Query Messages)",role:'Safe, idempotent read contracts (:Endpoint {http_method:"GET"}, :Message {sub_kind:"query"})',paths:"Layer 4 :Endpoint & :Message",core:!0},{name:"2. Query Handlers (-[:HANDLES_QUERY]->)",role:"Read-model projections and Dapper/SQL/ORM SELECT queries",paths:"**/Queries/**, **/*QueryHandler*",core:!0},{name:"3. Command Handlers (-[:HANDLES_COMMAND]->)",role:"Domain state mutations, transactional writes, and event publications",paths:"**/Commands/**, **/*CommandHandler*"},{name:"4. Storage & Broker Sinks (:Table & :Topic)",role:"READS_FROM allowed on query path; WRITES_TO and PUBLISHES strictly blocked",paths:"Layer 4 :Table & :Topic"}],edges:[{from:"QueryHandler / GET",to:"-[:READS_FROM]->(:Table)",allow:!0,code:"ALLOWED"},{from:"CommandHandler / POST",to:"-[:WRITES_TO]->(:Table)",allow:!0,code:"ALLOWED"},{from:"QueryHandler",to:"-[:CALLS*0..4]->()-[:WRITES_TO]->(:Table)",allow:!1,code:"SIG-CQRS-001",gateId:"SIG-CQRS-001"},{from:"QueryHandler",to:"-[:CALLS*1..3]->(CommandHandler)",allow:!1,code:"SIG-CQRS-002",gateId:"SIG-CQRS-002"},{from:"HTTP GET Endpoint",to:"-[:CALLS*0..5]->()-[:WRITES_TO]->(:Table)",allow:!1,code:"SIG-CQRS-003",gateId:"SIG-CQRS-003"}],gates:(c,y)=>[{id:"SIG-CQRS-001",name:"CQRS - Query Handlers Must Be Side-Effect Free",coords:"Method x Responsibility",pattern:"(q:Function)-[:HANDLES_QUERY]->(msg), (q)-[:CALLS*0..4]->(w)-[:WRITES_TO|PUBLISHES]->(target)",severity:"Error",description:"In CQRS, query handlers must only return data and never mutate database tables or publish events.",remediation:"Move database writes and event publishing out of the query path into an explicit Command Handler.",target:"{w.name} -> {target.name}",message:"Query handler '{q.name}' ({msg.name}) triggers state mutation on '{target.name}' via '{w.name}'",query:`MATCH (q:Function)-[:HANDLES_QUERY]->(msg:Message),
        (q)-[:CALLS*0..4]->(w:Function)-[r:WRITES_TO|PUBLISHES]->(target)
  WHERE NOT q.is_test AND NOT w.is_test
  RETURN DISTINCT q, msg, w, r, target`,platform:y,sampleViolation:{file:"packages/core/src/invoice/commands/handlers/find-public-invoice.handler.ts",line:46,symbol:"FindPublicInvoiceHandler.execute (FindPublicInvoiceQuery)",target:'InvoiceService.markViewed -> table "invoice"',detail:'QueryHandler mutates table "invoice" 2 hops deep via InvoiceService.markViewed.'}},{id:"SIG-CQRS-002",name:"CQRS - Queries Must Not Invoke Command Handlers",coords:"Method x Boundaries",pattern:"(q:Function)-[:HANDLES_QUERY]->(), (q)-[:CALLS*1..3]->(c:Function)-[:HANDLES_COMMAND]->()",severity:"Error",description:"Query handlers must remain strictly separated from command execution paths and never dispatch or invoke command handlers.",remediation:"Decouple the read model from command execution; dispatch commands explicitly from the workflow caller.",target:"{q.name} -> {c.name}",message:"Query handler '{q.name}' ({qmsg.name}) invokes command handler '{c.name}' ({cmd.name})",query:`MATCH (q:Function)-[:HANDLES_QUERY]->(qmsg:Message),
        (q)-[:CALLS*1..3]->(c:Function)-[:HANDLES_COMMAND]->(cmd:Message)
  WHERE NOT q.is_test AND NOT c.is_test
  RETURN DISTINCT q, qmsg, c, cmd`,platform:y,sampleViolation:{file:"src/Modules/Wallet/Queries/GetWalletQueryHandler.cs",line:39,symbol:"GetWalletQueryHandler.Handle",target:"EnsureDefaultWalletCommandHandler.Handle",detail:"Query handler dispatches EnsureDefaultWalletCommand when wallet record is missing."}},{id:"SIG-CQRS-003",name:"CQRS - HTTP GET Endpoints Must Be Read-Only",coords:"Method x Boundaries",pattern:'(ep:Endpoint {http_method:"GET"})-[:TRIGGERS]->(fn)-[:CALLS*0..5]->(w)-[:WRITES_TO]->(target)',severity:"Error",description:"HTTP GET endpoints represent queries and must be safe and idempotent without mutating database tables or publishing events.",remediation:"Route state-changing operations through POST/PUT/PATCH/DELETE command endpoints.",target:"{ep.name} -> {w.name} -> {target.name}",message:"HTTP GET endpoint '{ep.name}' handled by '{fn.name}' mutates '{target.name}' via '{w.name}'",query:`MATCH (ep:Endpoint)-[:EXPOSED_BY|TRIGGERS]->(fn:Function)
        -[:CALLS*0..5]->(w:Function)-[r:WRITES_TO|PUBLISHES]->(target)
  WHERE ep.http_method = 'GET' AND NOT fn.is_test AND NOT w.is_test
  RETURN DISTINCT fn, ep, w, r, target`,platform:y,sampleViolation:{file:"src/Api/Endpoints/WalletEndpoints.cs",line:28,symbol:"GET:/api/v1/wallet/me",target:"WalletService.GetOrCreateAsync -> Wallets.Add",detail:'HTTP GET endpoint triggers SQL INSERT on table "Wallets" 3 hops downstream.'}}]},{slug:"scope-and-async-cost",category:"runtime",shortName:"Control Scopes & Async Cost",fileName:"scope-and-async-cost.arch",title:"Control Scopes, Async-in-Loop Waterfalls & Resource Safety",tagline:"Use Layer 3 Scope trees to block N+1 sequential awaits in loops, defer/using leaks in loops, and await inside locks.",coreInvariant:"Every function’s nested control-flow and resource blocks are indexed as Layer 3 :Scope nodes (kind: try, catch, finally, loop, branch, resource, lock, unsafe, task_spawn) with depth, loop_depth, await_count, and cognitive_complexity.",whyItMatters:["A function can pass every typechecker and unit test on a 3-row fixture, then bring down production on 5,000 items because an await expression or Go defer resource cleanup sits inside a nested loop scope (loop_depth >= 1).",'Similarly, awaiting an asynchronous operation inside a synchronization lock (:Scope {kind: "lock", await_count: > 0}) or accumulating a 6-level nested pyramid of loops and branches (cognitive_complexity > 25) creates latent deadlocks and unmaintainable control flow.'],howItErodes:[{title:"Sequential Await Waterfall Inside a Loop (O(N) Latency)",scenario:"An AI agent writes a clean-looking for/foreach loop that awaits a database query or HTTP call on every iteration instead of batching ids or using Task.WhenAll / Promise.all.",codeExample:`// [VIOLATION: SIG-SCOPE-001] Layer 3 :Scope { kind: 'loop', loop_depth: 1, await_count: 2 }
public async Task SyncInvoicesAsync(IEnumerable<Guid> ids)
{
    foreach (var id in ids) // :Scope (loop)
    {
        var inv = await _db.LoadInvoiceAsync(id);   // await #1 inside loop
        await _erpClient.PushInvoiceAsync(inv);     // await #2 inside loop
    }
}`},{title:"Deferred Resource Cleanup Inside a Loop or Await Inside a Lock",scenario:"In Go, placing defer file.Close() or defer rows.Close() inside a for loop delays cleanup until the outer function exits, exhausting file descriptors or DB connections.",codeExample:`// [VIOLATION: SIG-SCOPE-003] :Scope { kind: 'resource', target_type: 'defer', loop_depth: 1 }
for _, path := range files {
    f, err := os.Open(path)
    if err != nil { continue }
    defer f.Close() // Descriptor leak until function exit!
}`}],whyGraphBeatsLinters:"CodeExplorer’s Layer 3 Scope Tree Enricher builds the full hierarchy (Function)-[:DECLARES]->(Scope)-[:CONTAINS*]->(Scope) across polyglot codebases and computes exact loop_depth, await_count, cyclomatic_complexity, and cognitive_complexity on every function and scope block.",bestFit:["High-throughput C#, TypeScript, Go, Python, Rust, and Java backend services","Preventing AI-generated N+1 async waterfalls and resource exhaustion in PR checks"],avoidWhen:["CLI migration scripts where sequential 1-by-1 throttling inside a loop is intentional"],graphLayersUsed:["L3 :Function (cognitive_complexity, loop_await_count)","L3 :Scope (kind, loop_depth, await_count)"],layers:()=>[{name:"1. Function Entry (:Function)",role:"Aggregates cyclomatic_complexity, cognitive_complexity, max_nesting_depth, loop_await_count",paths:"Layer 3 :Function",core:!0},{name:'2. Loop & Branch Scopes (:Scope {kind: "loop" | "branch"})',role:"Tracks nesting depth, loop_depth, and sequential await_count inside iteration bodies",paths:"for, foreach, while, .map(async ...)"},{name:'3. Resource & Lock Scopes (:Scope {kind: "resource" | "lock"})',role:"Tracks using, await using, Go defer, Python with, lock, and synchronized blocks",paths:"using, defer, with, lock"},{name:'4. Try / Catch / Finally Scopes (:Scope {kind: "try" | "catch" | "finally"})',role:"Tracks exception target_type, is_empty, has_comment, and statement_count",paths:"try, catch, except, finally"}],edges:[{from:"Function",to:"-[:DECLARES]->(:Scope {loop_depth: 0})",allow:!0,code:"ALLOWED"},{from:"Loop Scope (loop_depth > 0)",to:"Sequential await (await_count > 0)",allow:!1,code:"SIG-SCOPE-001",gateId:"SIG-SCOPE-001"},{from:"Function",to:"cognitive_complexity > 25",allow:!1,code:"SIG-SCOPE-002",gateId:"SIG-SCOPE-002"},{from:"Loop / Lock Scope",to:"defer/using in loop OR await in lock",allow:!1,code:"SIG-SCOPE-003",gateId:"SIG-SCOPE-003"}],gates:(c,y)=>[{id:"SIG-SCOPE-001",name:"Performance - No Sequential Await Inside Loops",coords:"Method x Resources",pattern:"(fn:Function)-[:DECLARES|CONTAINS*1..6]->(s:Scope) WHERE s.loop_depth > 0 AND s.await_count > 0",severity:"Warning",description:"Sequential await expressions inside a loop execute I/O round-trips one-by-one (O(N) latency waterfall) instead of batching.",remediation:"Batch the query/request outside the loop or use bounded concurrency (Task.WhenAll / Promise.all).",target:"loop@{s.line} (depth={s.loop_depth}, awaits={s.await_count})",message:"Function '{fn.name}' executes {s.await_count} sequential await(s) inside a loop at line {s.line}",query:`MATCH (fn:Function)-[:DECLARES|CONTAINS*1..6]->(s:Scope)
  WHERE NOT coalesce(fn.is_test, false)
    AND s.loop_depth > 0
    AND s.await_count > 0
  RETURN DISTINCT fn, s`,platform:y,sampleViolation:{file:"src/Billing/Services/InvoiceSyncService.cs",line:88,symbol:"InvoiceSyncService.SyncBatchAsync",target:"loop@88 (depth=1, awaits=2)",detail:"Function executes 2 sequential awaits per iteration inside foreach loop (loop_await_count=2)."}},{id:"SIG-SCOPE-002",name:"Maintainability - Cognitive & Cyclomatic Complexity Ceiling",coords:"Method x Resources",pattern:"(fn:Function) WHERE fn.cognitive_complexity > 25 OR fn.cyclomatic_complexity > 15",severity:"Warning",description:"Functions with high depth-weighted cognitive complexity (> 25) or cyclomatic complexity (> 15) are error-prone and hard to test.",remediation:"Extract nested loop/branch/try-catch scopes into focused helper methods or use early guard clauses.",target:"cognitive={fn.cognitive_complexity}, cyclomatic={fn.cyclomatic_complexity}, depth={fn.max_nesting_depth}",message:"Function '{fn.name}' exceeds complexity ceiling (cognitive={fn.cognitive_complexity}, cyclomatic={fn.cyclomatic_complexity})",query:`MATCH (fn:Function)
  WHERE NOT coalesce(fn.is_test, false)
    AND fn.name <> '<module_init>'
    AND (coalesce(fn.cognitive_complexity, 0) > 25 OR coalesce(fn.cyclomatic_complexity, 0) > 15)
  RETURN fn`,platform:y,sampleViolation:{file:"src/Orders/Domain/DiscountRuleEvaluator.cs",line:114,symbol:"DiscountRuleEvaluator.EvaluateCampaignTree",target:"cognitive=34, cyclomatic=18, depth=5",detail:"Deeply nested 5-level loop/branch pyramid exceeds cognitive complexity ceiling (34 > 25)."}},{id:"SIG-SCOPE-003",name:"Reliability - No Resource Leak in Loop or Await in Lock",coords:"Method x Resources",pattern:'(s:Scope) WHERE (s.kind = "resource" AND s.loop_depth > 0) OR (s.kind = "lock" AND s.await_count > 0)',severity:"Error",description:"Allocating deferred/disposable resources inside a loop or awaiting inside a lock scope causes descriptor exhaustion or deadlocks.",remediation:"Move resource acquisition outside the loop (or extract a helper function for Go defer) and never await inside a lock.",target:"{s.kind}@{s.line} ({s.target_type})",message:"Function '{fn.name}' declares '{s.kind}' scope ({s.target_type}) at line {s.line} with loop_depth={s.loop_depth}, await_count={s.await_count}",query:`MATCH (fn:Function)-[:DECLARES|CONTAINS*1..6]->(s:Scope)
  WHERE NOT coalesce(fn.is_test, false)
    AND ((s.kind = 'resource' AND s.loop_depth > 0)
      OR (s.kind = 'lock' AND s.await_count > 0))
  RETURN DISTINCT fn, s`,platform:y,sampleViolation:{file:"internal/importer/archive_reader.go",line:63,symbol:"ArchiveReader.ImportAll",target:"resource@63 (defer)",detail:"Go defer statement declared inside for loop (loop_depth=1) delays file descriptor close until function exit."}}]},{slug:"transactions-outbox",category:"runtime",shortName:"Transactions & Outbox",fileName:"transactions-outbox.arch",title:"Database Transactions & Transactional Outbox Safety",tagline:"Prevent external HTTP calls inside open DB transactions, multi-table partial writes, and dual-write broker races.",coreInvariant:"Database transactions (:Transaction) must never span outbound network I/O (:ExternalService), commands mutating 2+ distinct tables must execute inside a transaction boundary, and functions mutating a SQL table must not publish directly to a message broker (:Topic) without an Outbox table.",whyItMatters:["Calling an external HTTP API (Stripe, SendGrid, internal microservice) while holding an open SQL transaction keeps row/table locks open across 5–30 second network timeouts, exhausting the database connection pool in seconds.","Conversely, writing to a database table and publishing directly to Kafka/RabbitMQ in the same method (Dual Write) guarantees data inconsistency whenever the broker publish fails after commit or the DB commit fails after publish."],howItErodes:[{title:"Outbound HTTP Call Inside an Open Database Transaction",scenario:"Inside a BeginTransactionAsync scope (or [Transactional] method), a handler updates an order row and then calls an external notification or payment webhook before committing.",codeExample:`// [VIOLATION: SIG-TX-001] Function executes in :Transaction AND calls :ExternalService
await using var tx = await _db.Database.BeginTransactionAsync();
await _db.Orders.Where(o => o.Id == id).ExecuteUpdateAsync(...);
// Holds PostgreSQL row locks while waiting on external HTTP response!
await _httpClient.PostAsJsonAsync("https://hooks.partner.io/notify", payload);
await tx.CommitAsync();`}],whyGraphBeatsLinters:"CodeExplorer models Layer 4 :Transaction boundaries (-[:EXECUTES_IN_TX]->), :Table mutations (-[:WRITES_TO]->), :Topic publications (-[:PUBLISHES_TO]->), and :ExternalService calls in the same graph, making cross-cutting transaction hazards trivial to query.",bestFit:["Financial, e-commerce, billing, and event-driven systems requiring atomic state transitions"],avoidWhen:["Read-only analytics services or stateless proxy gateways with no transactional storage"],graphLayersUsed:["L4 :Transaction","L4 :Table & :Topic","L4 :ExternalService"],layers:()=>[{name:"1. Command Handler / Use Case",role:"Opens transaction boundary and coordinates domain aggregate updates",paths:"Layer 3 :Function-[:HANDLES_COMMAND]->:Message",core:!0},{name:"2. Active Database Transaction (:Transaction)",role:"Wraps multi-table SQL mutations + Outbox table insert atomically",paths:"Layer 4 :Transaction (-[:EXECUTES_IN_TX]->)",core:!0},{name:"3. Transactional Outbox Relay Worker",role:"Polls or streams outbox_messages table after commit and publishes to :Topic",paths:"Layer 4 :Job / :Worker"},{name:"4. External HTTP Services & Message Brokers (:ExternalService, :Topic)",role:"Must be invoked outside the DB lock window or via Outbox relay",paths:"Layer 4 :ExternalService & :Topic"}],edges:[{from:"Transaction Scope",to:"Multi-Table SQL Writes + Outbox Insert",allow:!0,code:"ALLOWED"},{from:"Transaction Scope",to:"Outbound HTTP / gRPC Call",allow:!1,code:"SIG-TX-001",gateId:"SIG-TX-001"},{from:"Command Handler (2+ Tables)",to:"No Transaction Boundary",allow:!1,code:"SIG-TX-002",gateId:"SIG-TX-002"},{from:"DB Table Write",to:"Direct Broker Publish (No Outbox)",allow:!1,code:"SIG-TX-003",gateId:"SIG-TX-003"}],gates:(c,y)=>[{id:"SIG-TX-001",name:"Transactions - No External Network IO Inside DB Transaction",coords:"Method x Boundaries",pattern:"(fn:Function)-[:EXECUTES_IN_TX]->(tx:Transaction), (fn)-[:CALLS]->(es:ExternalService)",severity:"Error",description:"Invoking external HTTP/gRPC services inside an open database transaction holds row locks across network timeouts.",remediation:"Move outbound network calls outside the transaction scope or decouple them via a transactional Outbox event.",target:"{tx.name} -> {es.name}",message:"Function '{fn.name}' inside transaction '{tx.name}' calls external service '{es.name}'",query:`MATCH (fn:Function)-[:EXECUTES_IN_TX]->(tx:Transaction),
        (fn)-[:CALLS|CALLED_BY|ACCESSED_BY]-(es:ExternalService)
  WHERE NOT fn.is_test
  RETURN DISTINCT fn, tx, es`,platform:y,sampleViolation:{file:"src/Payments/Handlers/CapturePaymentCommandHandler.cs",line:72,symbol:"CapturePaymentCommandHandler.Handle",target:"tx:BeginTransactionAsync -> POST https://api.stripe.com/v1/charges",detail:"Outbound Stripe HTTP call executes while database transaction is open."}},{id:"SIG-TX-002",name:"Transactions - Multi-Table Write Without Transaction Boundary",coords:"Method x Responsibility",pattern:"(cmd:Function)-[:HANDLES_COMMAND]->(), count(DISTINCT tbl written) >= 2 without :Transaction",severity:"Warning",description:"Command handlers writing to multiple distinct tables without a transaction boundary leave partial state on mid-flight failures.",remediation:"Wrap multi-table command execution in an explicit database transaction or transactional pipeline behavior.",target:"{cmd.name} ({tableCount} tables)",message:"Command handler '{cmd.name}' ({m.name}) writes to {tableCount} distinct tables outside an active transaction",query:`MATCH (cmd:Function)-[:HANDLES_COMMAND]->(m:Message),
        (cmd)-[:CALLS*0..4]->(w:Function)-[:WRITES_TO]->(tbl:Table)
  WHERE NOT cmd.is_test AND NOT w.is_test
    AND NOT EXISTS((cmd)-[:EXECUTES_IN_TX]->(:Transaction))
  WITH cmd, m, count(DISTINCT tbl) AS tableCount
  WHERE tableCount >= 2
  RETURN cmd, m, tableCount`,platform:y,sampleViolation:{file:"src/Orders/Commands/TransferSubscriptionHandler.cs",line:44,symbol:"TransferSubscriptionHandler.Handle",target:"TransferSubscriptionHandler (3 tables)",detail:"Command mutates subscriptions,member_seats,audit_entries without a transaction boundary."}},{id:"SIG-TX-003",name:"Transactions - Dual Write to DB and Broker Without Outbox",coords:"Method x Responsibility",pattern:"(fn:Function)-[:WRITES_TO]->(tbl:Table) AND (fn)-[:PUBLISHES_TO]->(top:Topic) without outbox",severity:"Warning",description:"Writing to a database table and publishing directly to a message broker risks lost or phantom messages.",remediation:"Persist outgoing integration events to a transactional Outbox table in the same DB transaction.",target:"{tbl.name} + {top.name}",message:"Function '{fn.name}' performs dual write to table '{tbl.name}' and broker topic '{top.name}' without Outbox",query:`MATCH (fn:Function)-[:WRITES_TO]->(tbl:Table),
        (fn)-[:PUBLISHES|PUBLISHES_TO|PUBLISHED_BY]-(top:Topic)
  WHERE NOT fn.is_test
    AND NOT toLower(tbl.name) CONTAINS 'outbox'
  RETURN DISTINCT fn, tbl, top`,platform:y,sampleViolation:{file:"src/Orders/Services/OrderFulfillmentService.cs",line:105,symbol:"OrderFulfillmentService.CompleteOrderAsync",target:"orders + topic:order.completed",detail:'Function writes to SQL table "orders" and publishes directly to Kafka topic "order.completed".'}}]},{slug:"endpoint-security",category:"runtime",shortName:"Zero-Trust Endpoint Security",fileName:"endpoint-security.arch",title:"Zero-Trust Endpoint & Data Lineage Security Gates",tagline:"Trace every HTTP/GraphQL/gRPC route to the SQL tables it touches and verify authorization policies and fail-closed guards.",coreInvariant:'Every state-mutating endpoint (POST/PUT/PATCH/DELETE) and every endpoint reaching sensitive tables (:Table {sensitivity: "pii"|"pci"|"secret"}) must be guarded by an explicit Layer 4 :Policy, privileged routes (/admin, /internal, /billing) must require role/permission policies, and authorization guards must never contain empty catch blocks.',whyItMatters:["Most authorization bugs happen when a new endpoint or GraphQL mutation is added and the developer (or AI agent) forgets [Authorize] / @UseGuards, or uses a generic logged-in guard on an /admin or /billing endpoint that requires an explicit role.",'By combining Layer 4 :Endpoint, :Policy, transitive call chains (-[:CALLS*0..4]->), :Table sensitivity, and Layer 3 :Scope {kind: "catch"}, CodeExplorer audits authorization across the full request-to-database path.'],howItErodes:[{title:"Mutating Endpoint Reaching a Database Table Without a Policy Guard",scenario:"A new controller or FastAPI/NestJS route is wired up to a command handler that writes to a SQL table, but no authentication or role guard decorator is attached.",codeExample:`// [VIOLATION: SIG-SEC-001] POST endpoint mutates 'user_api_keys' table with no :Policy node
[HttpPost("api/v1/keys/rotate")] // Missing [Authorize] policy!
public async Task<IActionResult> RotateKey(RotateKeyCommand cmd)
    => Ok(await _mediator.Send(cmd)); // Transitively WRITES_TO table 'user_api_keys'`},{title:'Silent Exception Swallowing Inside an Auth Guard (:Scope {kind: "catch", is_empty: true})',scenario:"An authorization handler catches a token-parsing or permission-lookup exception with an empty catch block, inadvertently allowing execution to continue.",codeExample:`// [VIOLATION: SIG-SEC-005] Empty catch Scope inside Policy enforcement function
try {
    await _permissionVerifier.EnsureTenantAdminAsync(ctx.User);
} catch (Exception) {
    // Empty catch inside auth guard risks fail-open bypass!
}`}],whyGraphBeatsLinters:"A syntactic linter looking at an endpoint cannot tell whether that endpoint is a harmless healthcheck or whether 3 hops down the call chain it mutates a PII/billing database table. CodeExplorer joins :Endpoint, :Policy, transitive :Function calls, :Table sensitivity, and :Scope catch blocks in one query.",bestFit:["Multi-tenant SaaS backends, fintech/healthcare APIs, and public REST/GraphQL gateways"],avoidWhen:["Internal air-gapped CLI utilities with no HTTP/gRPC endpoints"],graphLayersUsed:['L3 :Scope {kind:"catch"}',"L4 :Endpoint & :Policy","L4 :Table (sensitivity)"],layers:()=>[{name:"1. Exposed API Endpoints (:Endpoint)",role:"REST, GraphQL, gRPC, and WebSocket routes with http_method and route_template",paths:"Layer 4 :Endpoint"},{name:"2. Authorization Policies & Guards (:Policy)",role:"Role, permission, authenticated, and custom_guard policies (-[:GUARDED_BY]->, -[:ENFORCED_BY]->)",paths:"Layer 4 :Policy",core:!0},{name:"3. Guard Enforcement Functions & Catch Scopes (:Function -> :Scope)",role:"Must fail closed on exceptions (zero empty catch scopes)",paths:'Layer 3 :Function & :Scope {kind:"catch"}',core:!0},{name:"4. Sensitive & Mutable SQL Tables (:Table)",role:"Classified tables (pii, pci, secret) and write sinks (-[:WRITES_TO]->)",paths:"Layer 4 :Table"}],edges:[{from:"Mutating Endpoint",to:"-[:GUARDED_BY]->(:Policy)",allow:!0,code:"ALLOWED"},{from:"Mutating Endpoint (No Policy)",to:"-[:CALLS*0..4]->()-[:WRITES_TO]->(:Table)",allow:!1,code:"SIG-SEC-001",gateId:"SIG-SEC-001"},{from:"Anonymous Endpoint",to:"Sensitive PII/PCI/Secret Table",allow:!1,code:"SIG-SEC-002",gateId:"SIG-SEC-002"},{from:"Privileged /admin or /billing Route",to:"Missing Role/Permission Policy",allow:!1,code:"SIG-SEC-003",gateId:"SIG-SEC-003"},{from:"Policy Guard Function",to:"Empty Catch Scope (is_empty: true)",allow:!1,code:"SIG-SEC-005",gateId:"SIG-SEC-005"}],gates:(c,y)=>[{id:"SIG-SEC-001",name:"Security - Unguarded Mutating Endpoint",coords:"Method x Boundaries",pattern:"(ep:Endpoint {POST/PUT/PATCH/DELETE})-[:CALLS*0..4]->(w)-[:WRITES_TO]->(tbl) without :Policy",severity:"Error",description:"State-mutating HTTP endpoints (POST, PUT, PATCH, DELETE) must declare an authorization Policy or explicit public marker.",remediation:"Attach [Authorize], @UseGuards, @PreAuthorize, or an explicit [AllowAnonymous] / @Public policy.",target:"{ep.name} -> {tbl.name}",message:"Mutating endpoint '{ep.name}' writes to '{tbl.name}' via '{w.name}' without a GUARDED_BY authorization policy",query:`MATCH (ep:Endpoint)-[:EXPOSED_BY|TRIGGERS]->(fn:Function)
        -[:CALLS*0..4]->(w:Function)-[:WRITES_TO]->(tbl:Table)
  WHERE ep.http_method IN ['POST', 'PUT', 'PATCH', 'DELETE']
    AND NOT fn.is_test AND NOT w.is_test
    AND NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy))
  RETURN DISTINCT fn, ep, w, tbl`,platform:y,sampleViolation:{file:"src/Api/Controllers/ApiKeysController.cs",line:49,symbol:"POST:/api/v1/keys/rotate",target:"POST:/api/v1/keys/rotate -> user_api_keys",detail:'Mutating POST endpoint writes to table "user_api_keys" without a GUARDED_BY Policy.'}},{id:"SIG-SEC-002",name:"Security - Unprotected Access to Sensitive (PII/PCI/Secret) Tables",coords:"Method x Boundaries",pattern:"(ep:Endpoint)-[:CALLS*0..4]->(acc)-[:READS_FROM|WRITES_TO]->(tbl {sensitivity: pii|pci|secret})",severity:"Warning",description:"Endpoints accessing tables classified as pii, pci, or secret must be protected by a non-anonymous authorization Policy.",remediation:"Protect the endpoint with an authenticated, role, permission, or custom_guard Policy.",target:"{ep.name} -> {tbl.name} ({tbl.sensitivity})",message:"Unprotected or anonymous endpoint '{ep.name}' accesses sensitive table '{tbl.name}' ({tbl.sensitivity})",query:`MATCH (ep:Endpoint)-[:EXPOSED_BY|TRIGGERS]->(fn:Function)
        -[:CALLS*0..4]->(acc:Function)-[:READS_FROM|WRITES_TO]->(tbl:Table)
  WHERE tbl.sensitivity IN ['pii', 'pci', 'secret']
    AND NOT fn.is_test AND NOT acc.is_test
    AND (NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy))
         OR EXISTS((ep)-[:GUARDED_BY]->(:Policy {sub_kind: 'anonymous'})))
  RETURN DISTINCT fn, ep, acc, tbl`,platform:y,sampleViolation:{file:"src/Users/Controllers/ProfileExportController.cs",line:33,symbol:"GET:/api/v1/users/export",target:"GET:/api/v1/users/export -> customer_kyc_documents (pii)",detail:'Unguarded endpoint reads PII-classified table "customer_kyc_documents".'}},{id:"SIG-SEC-003",name:"Security - Privileged Route Without Role or Permission Policy",coords:"Method x Boundaries",pattern:"(ep:Endpoint {/admin|/internal|/billing}) without :Policy {sub_kind: role|permission|custom_guard}",severity:"Error",description:"Privileged routes (/admin, /internal, /billing, /roles, /permissions) must enforce role, permission, or custom_guard authorization.",remediation:'Add a role or permission policy (e.g. [Authorize(Roles = "Admin")], @Roles, @PreAuthorize).',target:"{ep.name}",message:"Privileged endpoint '{ep.name}' in '{ep.file_path}' lacks a role, permission, or custom_guard Policy",query:`MATCH (ep:Endpoint)
  WHERE (toLower(ep.route_template) CONTAINS '/admin'
      OR toLower(ep.route_template) CONTAINS '/internal'
      OR toLower(ep.route_template) CONTAINS '/billing'
      OR toLower(ep.route_template) CONTAINS '/roles'
      OR toLower(ep.route_template) CONTAINS '/permissions')
    AND NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy {sub_kind: 'role'}))
    AND NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy {sub_kind: 'permission'}))
    AND NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy {sub_kind: 'custom_guard'}))
  RETURN DISTINCT ep`,platform:y,sampleViolation:{file:"src/Billing/Controllers/AdminBillingController.cs",line:61,symbol:"POST:/api/v1/admin/billing/credit",target:"POST:/api/v1/admin/billing/credit",detail:"Privileged /admin/billing route only requires basic login instead of a role or permission policy."}},{id:"SIG-SEC-005",name:"Security - Silent Exception Swallowing in Auth Guard",coords:"Method x Implementation",pattern:'(pol:Policy)-[:ENFORCED_BY]->(fn:Function)-[:DECLARES|CONTAINS*1..4]->(c:Scope {kind:"catch", is_empty:true})',severity:"Error",description:"Empty catch blocks inside authorization guard or requirement handler functions can silently fail open and bypass access control.",remediation:"Explicitly deny access (return false / throw Unauthorized) and log the failure inside the catch block.",target:"{pol.name} -> {fn.name}",message:"Authorization guard '{fn.name}' enforcing policy '{pol.name}' contains an empty catch block at line {c.line}",query:`MATCH (pol:Policy)-[:ENFORCED_BY]->(fn:Function)-[:DECLARES|CONTAINS*1..4]->(c:Scope)
  WHERE c.kind = 'catch' AND c.is_empty = true AND NOT fn.is_test
  RETURN DISTINCT fn, pol, c`,platform:y,sampleViolation:{file:"src/Auth/Guards/TenantAdminGuard.cs",line:44,symbol:"TenantAdminGuard.CanActivateAsync",target:"Policy:TenantAdmin -> TenantAdminGuard.CanActivateAsync",detail:"Empty catch Scope at line 44 inside authorization guard can silently fail open."}}]}],Au=["agnostic","dotnet","typescript","go","python","java"];function Iu(c){const y=c.coords.split(" x ");return[`id: ${c.id}`,"category: Architectural",`platform: ${c.platform}`,`scope: ${y[0]||"Module"}`,`dimension: ${y[1]||"Boundaries"}`,`severity: ${c.severity}`,`name: ${c.name}`,`description: ${c.description}`,`remediation: ${c.remediation}`,`target: "${c.target}"`,`message: "${c.message}"`,"query: |-",`  ${c.query}`,"ratchet:","  enabled: true",`  baseline: baselines/${c.id}.json`].join(`
`)}function zi(c,y,m){return`${["# CodeExplorer Semantic Invariant Gate Pack (v2 Node-First & Edge-Aware)",`# Pack: ${c.slug} | Stack: ${y}`,`# Save to .ce/gates/${c.slug}.yaml and run: ce gate check`,"---"].join(`
`)}
${m.map(Iu).join(`
---
`)}
`}const Lu=({pack:c,gatesCount:y,stackLabel:m,onOpenTopology:L,onOpenAllYaml:B})=>i.jsxs("article",{className:"ide-doc",children:[i.jsxs("header",{className:"ide-doc-header",children:[i.jsxs("div",{className:"ide-doc-badges",children:[i.jsx("code",{className:"ide-badge ide-badge--accent",children:c.category==="structural"?"Structural Style":"Runtime & Dataflow Invariant"}),i.jsxs("code",{className:"ide-badge",children:[y," Semantic Invariant Gates"]}),i.jsxs("code",{className:"ide-badge",children:["Preset: ",m]})]}),i.jsx("h2",{className:"ide-doc-title",children:c.title}),i.jsx("p",{className:"ide-doc-tagline",children:c.tagline})]}),i.jsxs("div",{className:"ide-callout ide-callout--invariant",children:[i.jsx("div",{className:"ide-callout-label",children:"THE CORE INVARIANT"}),i.jsx("p",{className:"ide-callout-text",children:c.coreInvariant})]}),i.jsxs("section",{className:"ide-doc-section",children:[i.jsx("h3",{className:"ide-doc-h3",children:"1. Why This Architecture Matters in Production"}),i.jsx("div",{className:"ide-prose-stack",children:c.whyItMatters.map((I,O)=>i.jsx("p",{children:I},O))})]}),i.jsxs("section",{className:"ide-doc-section",children:[i.jsx("h3",{className:"ide-doc-h3",children:"2. How It Erodes in Practice (and Under AI Coding Agents)"}),i.jsx("div",{className:"ide-erosion-grid",children:c.howItErodes.map((I,O)=>i.jsxs("div",{className:"ide-erosion-card",children:[i.jsxs("div",{className:"ide-erosion-head",children:[i.jsxs("span",{className:"ide-erosion-num",children:["FAILURE MODE 0",O+1]}),i.jsx("h4",{className:"ide-erosion-title",children:I.title})]}),i.jsx("p",{className:"ide-erosion-desc",children:I.scenario}),i.jsx("pre",{className:"ide-code-snippet",children:i.jsx("code",{children:I.codeExample})})]},O))})]}),i.jsxs("section",{className:"ide-doc-section",children:[i.jsx("h3",{className:"ide-doc-h3",children:"3. Why File-Level Linters & ArchUnit Miss It (5-Layer Graph Advantage)"}),i.jsx("div",{className:"ide-callout ide-callout--graph",children:i.jsx("p",{className:"ide-callout-text",children:c.whyGraphBeatsLinters})})]}),i.jsxs("section",{className:"ide-doc-section",children:[i.jsx("h3",{className:"ide-doc-h3",children:"4. Engineering Trade-Offs: When to Use vs When to Skip"}),i.jsxs("div",{className:"ide-tradeoff-grid",children:[i.jsxs("div",{className:"ide-tradeoff-box ide-tradeoff-box--fit",children:[i.jsx("div",{className:"ide-tradeoff-head",children:"✓ Best Fit When"}),i.jsx("ul",{className:"ide-bullet-list",children:c.bestFit.map((I,O)=>i.jsx("li",{children:I},O))})]}),i.jsxs("div",{className:"ide-tradeoff-box ide-tradeoff-box--avoid",children:[i.jsx("div",{className:"ide-tradeoff-head",children:"✕ Avoid or Keep Simple When"}),i.jsx("ul",{className:"ide-bullet-list",children:c.avoidWhen.map((I,O)=>i.jsx("li",{children:I},O))})]})]})]}),i.jsxs("footer",{className:"ide-doc-footer",children:[i.jsx("button",{type:"button",className:"btn",onClick:L,children:"Inspect Layer Topology & Forbidden Edges →"}),i.jsxs("button",{type:"button",className:"btn btn--primary",onClick:B,children:["View Executable ",c.slug,".gates.yaml (",y," gates) →"]})]})]}),xu=({pack:c,layers:y,gates:m,stackLabel:L,onInspectGate:B})=>i.jsxs("div",{className:"ide-topology-view",children:[i.jsxs("div",{className:"ide-topo-split",children:[i.jsxs("div",{className:"ide-topo-diagram-box",children:[i.jsxs("div",{className:"ide-box-head",children:[i.jsxs("div",{children:[i.jsx("h3",{className:"ide-box-title",children:"Layer & Boundary Blueprint"}),i.jsxs("p",{className:"ide-box-sub",children:["Stack paths adapted for ",i.jsx("code",{children:L})]})]}),i.jsxs("div",{className:"blueprint-legend",children:[i.jsx("code",{className:"legend-tag legend-tag--allow",children:"ALLOWED"}),i.jsx("code",{className:"legend-tag legend-tag--block",children:"BLOCKED BY GATE"})]})]}),i.jsx("div",{className:"ide-layers-stack",children:y.map((I,O)=>i.jsxs("div",{className:`ide-layer-card${I.core?" is-core":""}`,children:[i.jsxs("div",{className:"ide-layer-card-top",children:[i.jsx("span",{className:"ide-layer-name",children:I.name}),i.jsx("code",{className:"ide-layer-path",children:I.paths})]}),i.jsx("p",{className:"ide-layer-role",children:I.role})]},O))})]}),i.jsxs("div",{className:"ide-topo-edges-box",children:[i.jsx("div",{className:"ide-box-head",children:i.jsxs("div",{children:[i.jsx("h3",{className:"ide-box-title",children:"Allowed vs Blocked Graph Transitions"}),i.jsx("p",{className:"ide-box-sub",children:"Click any blocked transition to open its v2 Cypher gate YAML"})]})}),i.jsx("div",{className:"ide-edge-list",children:c.edges.map((I,O)=>I.allow?i.jsxs("div",{className:"ide-edge-item is-allowed",children:[i.jsxs("div",{className:"ide-edge-flow",children:[i.jsx("strong",{children:I.from}),i.jsx("span",{className:"ide-edge-arrow",children:"→"}),i.jsx("span",{children:I.to})]}),i.jsx("code",{className:"ide-edge-badge is-ok",children:I.code})]},O):i.jsxs("button",{type:"button",className:"ide-edge-item is-blocked",onClick:()=>I.gateId&&B(I.gateId),children:[i.jsxs("div",{className:"ide-edge-flow",children:[i.jsx("strong",{children:I.from}),i.jsx("span",{className:"ide-edge-arrow",children:"↛"}),i.jsx("span",{children:I.to})]}),i.jsxs("code",{className:"ide-edge-badge is-bad",children:["BLOCKED · ",I.code," →"]})]},O))})]})]}),i.jsxs("div",{className:"ide-gates-table-box",children:[i.jsxs("div",{className:"ide-box-head",children:[i.jsxs("h3",{className:"ide-box-title",children:["Included Semantic Invariant Gates (",m.length,")"]}),i.jsx("span",{className:"ide-box-sub",children:"Click any row to inspect its v2 Node-First YAML & Cypher query"})]}),i.jsx("div",{className:"table-surface",children:i.jsxs("table",{className:"bench-table",children:[i.jsx("thead",{children:i.jsxs("tr",{children:[i.jsx("th",{children:"Gate ID & Name"}),i.jsx("th",{children:"FOIM Coordinates"}),i.jsx("th",{children:"Forbidden Graph Pattern"}),i.jsx("th",{children:"Severity"}),i.jsx("th",{children:"Action"})]})}),i.jsx("tbody",{children:m.map(I=>i.jsxs("tr",{children:[i.jsxs("td",{children:[i.jsx("code",{children:I.id}),i.jsx("br",{}),i.jsx("strong",{children:I.name})]}),i.jsx("td",{children:I.coords}),i.jsx("td",{children:i.jsx("code",{children:I.pattern})}),i.jsx("td",{className:"cell-num",children:i.jsx("code",{className:`badge ${I.severity==="Error"?"badge--bad":"badge--accent"}`,children:I.severity})}),i.jsx("td",{className:"cell-num",children:i.jsx("button",{type:"button",className:"ide-mini-btn",onClick:()=>B(I.id),children:"Open YAML →"})})]},I.id))})]})})]})]}),Nu=()=>{const[c,y]=ze.useState("clean-architecture"),[m,L]=ze.useState("overview"),[B,I]=ze.useState("agnostic"),[O,ee]=ze.useState(null),[z,Z]=ze.useState("problems"),[ae,ie]=ze.useState(!0),[Se,q]=ze.useState(null),S=ze.useMemo(()=>ys.find(x=>x.slug===c)||ys[0],[c]),ue=Sd[B],Te=ze.useMemo(()=>S.layers(ue),[S,ue]),Ae=ze.useMemo(()=>S.gates(ue,B),[S,ue,B]),gt=ze.useMemo(()=>ys.filter(x=>x.category==="structural"),[]),Me=ze.useMemo(()=>ys.filter(x=>x.category==="runtime"),[]),F=ze.useMemo(()=>{if(!O)return Ae;const x=Ae.filter(ke=>ke.id===O);return x.length>0?x:Ae},[Ae,O]),Q=ze.useMemo(()=>zi(S,B,F),[S,B,F]),le=ze.useMemo(()=>Q.trimEnd().split(`
`),[Q]);function ce(x){q(x),setTimeout(()=>{q(ke=>ke===x?null:ke)},1800)}function xe(x){y(x),ee(null)}function Ee(x){ee(x),L("yaml")}function Ne(){typeof navigator<"u"&&navigator.clipboard&&navigator.clipboard.writeText(Q).then(()=>ce("Copied YAML"))}function Ge(){const x=zi(S,B,Ae),ke=`Inspect my workspace using CodeExplorer get_architecture_map, adapt the following '${S.title}' (${B}) Semantic Invariant Gate pack to match our actual folder and project paths, save the rules to .ce/gates/${S.slug}.yaml, run check_semantic_gates, and freeze existing baseline debt via ce gate ratchet --update:

`+x;typeof navigator<"u"&&navigator.clipboard&&navigator.clipboard.writeText(ke).then(()=>ce("Copied AI Prompt"))}function st(){const x=zi(S,B,Ae),ke=new Blob([x],{type:"text/yaml;charset=utf-8"}),Oe=URL.createObjectURL(ke),Be=document.createElement("a");Be.href=Oe,Be.download=`${S.slug}-${B}.gates.yaml`,document.body.appendChild(Be),Be.click(),document.body.removeChild(Be),URL.revokeObjectURL(Oe),ce("Downloaded .yaml")}const te=B==="agnostic"?"ce gate check --scan":`ce gate check -p ${B} --scan`;return i.jsxs("main",{id:"main-content",className:"arch-page",children:[i.jsx("section",{className:"arch-top-header",children:i.jsxs("div",{className:"wrap arch-top-bar",children:[i.jsxs("div",{className:"arch-top-copy",children:[i.jsxs("div",{className:"arch-eyebrow-row",children:[i.jsx("code",{className:"arch-eyebrow-badge",children:"ARCHITECTURE EXPLORER & GATE PACKS"}),i.jsxs("span",{className:"arch-eyebrow-meta",children:["10 packs · ",ys.reduce((x,ke)=>x+ke.gates(ue,B).length,0)," executable v2 Cypher invariants"]})]}),i.jsx("h1",{className:"arch-main-title",children:"Read the architecture. Understand how it breaks. Execute the rules."})]}),i.jsxs("div",{className:"arch-top-actions",children:[i.jsx("button",{type:"button",className:"btn",onClick:Ge,children:Se==="Copied AI Prompt"?"Prompt Copied!":"Copy AI Adapt Prompt"}),i.jsx("button",{type:"button",className:"btn btn--primary",onClick:st,children:Se==="Downloaded .yaml"?"Downloaded!":`Download ${S.slug}.yaml`})]})]})}),i.jsx("section",{className:"arch-workbench-section","aria-label":"Architecture IDE Workbench",children:i.jsx("div",{className:"wrap",children:i.jsxs("div",{className:"ide-shell",children:[i.jsxs("div",{className:"ide-titlebar",children:[i.jsxs("div",{className:"ide-titlebar-left",children:[i.jsxs("span",{className:"ide-window-dots","aria-hidden":"true",children:[i.jsx("span",{className:"ide-dot ide-dot--1"}),i.jsx("span",{className:"ide-dot ide-dot--2"}),i.jsx("span",{className:"ide-dot ide-dot--3"})]}),i.jsxs("span",{className:"ide-workspace-label",children:["code-explorer-architectures — ",i.jsx("code",{children:S.fileName})]})]}),i.jsxs("div",{className:"ide-stack-bar",role:"group","aria-label":"Language stack preset",children:[i.jsx("span",{className:"ide-stack-label",children:"Stack paths:"}),Au.map(x=>i.jsx("button",{type:"button",className:`ide-stack-pill${B===x?" is-active":""}`,"aria-pressed":B===x,onClick:()=>I(x),children:Sd[x].label},x))]})]}),i.jsxs("div",{className:"ide-body",children:[i.jsxs("aside",{className:"ide-sidebar","aria-label":"Architecture packs explorer",children:[i.jsxs("div",{className:"ide-sidebar-header",children:[i.jsx("span",{children:"EXPLORER"}),i.jsx("code",{className:"ide-sidebar-count",children:"10 PACKS"})]}),i.jsxs("div",{className:"ide-tree",children:[i.jsxs("div",{className:"ide-folder-group",children:[i.jsxs("div",{className:"ide-folder-title",children:[i.jsx("span",{className:"ide-chevron","aria-hidden":"true",children:"▾"}),i.jsx("span",{children:"STRUCTURAL-STYLES"})]}),i.jsx("ul",{className:"ide-file-list",role:"listbox","aria-label":"Structural architecture styles",children:gt.map(x=>{const ke=x.slug===S.slug,Oe=x.gates(ue,B).length;return i.jsx("li",{children:i.jsxs("button",{type:"button",role:"option","aria-selected":ke,className:`ide-file-btn${ke?" is-selected":""}`,onClick:()=>xe(x.slug),children:[i.jsx("span",{className:"ide-file-icon ide-file-icon--arch","aria-hidden":"true",children:"◆"}),i.jsx("span",{className:"ide-file-name",children:x.shortName}),i.jsx("code",{className:"ide-file-badge",children:Oe})]})},x.slug)})})]}),i.jsxs("div",{className:"ide-folder-group",children:[i.jsxs("div",{className:"ide-folder-title",children:[i.jsx("span",{className:"ide-chevron","aria-hidden":"true",children:"▾"}),i.jsx("span",{children:"RUNTIME-INVARIANTS"})]}),i.jsx("ul",{className:"ide-file-list",role:"listbox","aria-label":"Runtime architectural invariants",children:Me.map(x=>{const ke=x.slug===S.slug,Oe=x.gates(ue,B).length;return i.jsx("li",{children:i.jsxs("button",{type:"button",role:"option","aria-selected":ke,className:`ide-file-btn${ke?" is-selected":""}`,onClick:()=>xe(x.slug),children:[i.jsx("span",{className:"ide-file-icon ide-file-icon--runtime","aria-hidden":"true",children:"⚡"}),i.jsx("span",{className:"ide-file-name",children:x.shortName}),i.jsx("code",{className:"ide-file-badge",children:Oe})]})},x.slug)})})]})]}),i.jsxs("div",{className:"ide-sidebar-foot",children:[i.jsx("div",{className:"ide-sidebar-foot-label",children:"Graph Layers Active"}),i.jsx("div",{className:"ide-layer-pills",children:S.graphLayersUsed.map(x=>i.jsx("code",{className:"ide-layer-tag",children:x},x))})]})]}),i.jsxs("div",{className:"ide-main",children:[i.jsxs("div",{className:"ide-tabs-bar",children:[i.jsxs("div",{className:"ide-tabs",role:"tablist","aria-label":"Architecture inspector views",children:[i.jsxs("button",{type:"button",role:"tab","aria-selected":m==="overview",className:`ide-tab${m==="overview"?" is-active":""}`,onClick:()=>L("overview"),children:[i.jsx("span",{className:"ide-tab-icon ide-tab-icon--md","aria-hidden":"true",children:"M↓"}),i.jsx("span",{children:"OVERVIEW.md"})]}),i.jsxs("button",{type:"button",role:"tab","aria-selected":m==="topology",className:`ide-tab${m==="topology"?" is-active":""}`,onClick:()=>L("topology"),children:[i.jsx("span",{className:"ide-tab-icon ide-tab-icon--graph","aria-hidden":"true",children:"◈"}),i.jsx("span",{children:"TOPOLOGY.graph"})]}),i.jsxs("button",{type:"button",role:"tab","aria-selected":m==="yaml",className:`ide-tab${m==="yaml"?" is-active":""}`,onClick:()=>L("yaml"),children:[i.jsx("span",{className:"ide-tab-icon ide-tab-icon--yaml","aria-hidden":"true"}),i.jsxs("span",{children:[S.slug,".gates.yaml"]}),i.jsx("code",{className:"ide-tab-count",children:Ae.length})]})]}),i.jsx("div",{className:"ide-tab-actions",children:i.jsx("button",{type:"button",className:"ide-mini-btn",onClick:Ne,title:"Copy YAML gate pack to clipboard",children:Se==="Copied YAML"?"Copied!":"Copy YAML"})})]}),i.jsxs("div",{className:"ide-breadcrumbs","aria-label":"Breadcrumb",children:[i.jsx("span",{children:"architectures"}),i.jsx("span",{className:"ide-crumb-sep",children:"/"}),i.jsx("span",{children:S.category==="structural"?"structural-styles":"runtime-invariants"}),i.jsx("span",{className:"ide-crumb-sep",children:"/"}),i.jsx("strong",{className:"ide-crumb-current",children:S.slug}),i.jsx("span",{className:"ide-crumb-sep",children:"/"}),i.jsx("code",{children:m==="overview"?"OVERVIEW.md":m==="topology"?"TOPOLOGY.graph":`${S.slug}.gates.yaml`})]}),i.jsxs("div",{className:"ide-editor-stage",children:[m==="overview"&&i.jsx(Lu,{pack:S,gatesCount:Ae.length,stackLabel:ue.label,onOpenTopology:()=>L("topology"),onOpenAllYaml:()=>{ee(null),L("yaml")}}),m==="topology"&&i.jsx(xu,{pack:S,layers:Te,gates:Ae,stackLabel:ue.label,onInspectGate:Ee}),m==="yaml"&&i.jsxs("div",{className:"ide-yaml-view",children:[i.jsxs("div",{className:"ide-yaml-toolbar",children:[i.jsxs("div",{className:"ide-gate-filter-pills",children:[i.jsxs("button",{type:"button",className:`ide-stack-pill${O===null?" is-active":""}`,onClick:()=>ee(null),children:["All Gates (",Ae.length,")"]}),Ae.map(x=>i.jsx("button",{type:"button",className:`ide-stack-pill${O===x.id?" is-active":""}`,onClick:()=>ee(x.id),children:x.id},x.id))]}),i.jsxs("div",{className:"ide-yaml-actions",children:[i.jsx("button",{type:"button",className:"ide-mini-btn",onClick:Ne,children:Se==="Copied YAML"?"Copied!":"Copy YAML"}),i.jsx("button",{type:"button",className:"ide-mini-btn",onClick:st,children:"Download .yaml"})]})]}),i.jsxs("div",{className:"ide-code-editor",role:"region","aria-label":"Gate YAML source",children:[i.jsx("div",{className:"ide-line-gutter","aria-hidden":"true",children:le.map((x,ke)=>i.jsx("span",{children:ke+1},ke))}),i.jsx("pre",{className:"ide-yaml-pre",children:i.jsx("code",{children:Q})})]})]})]}),i.jsxs("div",{className:`ide-bottom-panel${ae?" is-open":" is-collapsed"}`,children:[i.jsxs("div",{className:"ide-bottom-bar",children:[i.jsxs("div",{className:"ide-bottom-tabs",role:"tablist","aria-label":"Bottom panel views",children:[i.jsxs("button",{type:"button",role:"tab","aria-selected":z==="problems",className:`ide-bottom-tab${z==="problems"?" is-active":""}`,onClick:()=>{Z("problems"),ie(!0)},children:[i.jsx("span",{children:"PROBLEMS"}),i.jsx("code",{className:"ide-problem-count",children:Ae.length})]}),i.jsx("button",{type:"button",role:"tab","aria-selected":z==="terminal",className:`ide-bottom-tab${z==="terminal"?" is-active":""}`,onClick:()=>{Z("terminal"),ie(!0)},children:i.jsx("span",{children:"TERMINAL — ce gate check"})})]}),i.jsx("button",{type:"button",className:"ide-bottom-toggle",onClick:()=>ie(x=>!x),"aria-label":ae?"Collapse bottom panel":"Expand bottom panel",children:ae?"▾ Hide Panel":"▴ Show Panel"})]}),ae&&i.jsx("div",{className:"ide-bottom-body",children:z==="problems"?i.jsx("ul",{className:"ide-problems-list","aria-label":"Simulated gate violations",children:Ae.map(x=>i.jsx("li",{className:"ide-problem-row",children:i.jsxs("button",{type:"button",className:"ide-problem-btn",onClick:()=>Ee(x.id),children:[i.jsx("span",{className:`ide-problem-sev ${x.severity==="Error"?"is-err":"is-warn"}`,children:x.severity==="Error"?"✕":"⚠"}),i.jsx("code",{className:"ide-problem-id",children:x.id}),i.jsxs("span",{className:"ide-problem-msg",children:[i.jsx("strong",{children:x.sampleViolation.symbol})," →"," ",i.jsx("code",{children:x.sampleViolation.target})," — ",x.sampleViolation.detail]}),i.jsxs("code",{className:"ide-problem-loc",children:[x.sampleViolation.file,":",x.sampleViolation.line]})]})},x.id))}):i.jsx("pre",{className:"ide-terminal-pre",children:i.jsxs("code",{children:[`$ ${te}
`,`--- Semantic Invariant Gates Evaluation (${S.title}) ---
`,Ae.map(x=>`[FAIL] ${x.id.padEnd(14)} ${x.severity.padEnd(8)} ${x.sampleViolation.file}:${x.sampleViolation.line}  ${x.sampleViolation.symbol} -> ${x.sampleViolation.target}`).join(`
`),`

# Freeze legacy brownfield violations as a SHA-256 baseline ratchet so CI blocks only net-new leaks:
`,`$ ce gate ratchet --update
`,`✓ Recorded ${Ae.length} baseline fingerprints in .ce/baselines/. Subsequent 'ce gate check' exits 0.`]})})})]})]})]}),i.jsxs("div",{className:"ide-statusbar",children:[i.jsxs("div",{className:"ide-statusbar-left",children:[i.jsx("span",{className:"ide-status-remote",children:"⇄ CodeExplorer Graph Engine"}),i.jsx("span",{children:"main*"}),i.jsxs("span",{children:["✗ ",Ae.filter(x=>x.severity==="Error").length," Errors · ⚠"," ",Ae.filter(x=>x.severity==="Warning").length," Warnings"]})]}),i.jsxs("div",{className:"ide-statusbar-right",children:[i.jsxs("span",{children:["Stack: ",ue.label]}),i.jsx("span",{children:"OpenCypher v2 Node-First"}),i.jsx("span",{children:"SQLite .ce/graph.db"})]})]})]})})})]})};function Ru(){if(typeof window>"u"||typeof document>"u")return()=>{};for(var c={commonProperties:[{name:"id",sourceName:"Id",type:"string",description:"Globally unique deterministic URN identifier of the node."},{name:"name",sourceName:"Name",type:"string",description:"Human-readable symbol, contract, or resource name."},{name:"path",sourceName:"Path",type:"string",description:"Workspace-relative path of the container or declaration."},{name:"project_id",sourceName:"ProjectId",type:"string",description:"URN of the enclosing compilation project, when applicable."}],nodes:[{kind:"Domain",pluralLabel:"Domains",layerId:5,layerKey:"L5_logical",icon:"globe",order:1,idScheme:"{workspaceId}:dom:{domainKey}",purpose:"Represents a high-level business domain (e.g. Core, Supporting, Generic, Shared) containing one or more bounded contexts in Level 5 (Logical Structure).",properties:[{name:"name",sourceName:"Name",type:"string",description:"The canonical domain name."},{name:"display_name",sourceName:"DisplayName",type:"string",description:"The human-readable display name of the domain."},{name:"domain_type",sourceName:"DomainType",type:"enum (DomainType)",description:"The DDD classification of the domain (Core, Supporting, Generic, Shared)."},{name:"summary",sourceName:"Summary",type:"string",description:"A concise summary of the domain's business responsibility."},{name:"path",sourceName:"Path",type:"string",description:"Primary path associated with the domain."}],outEdges:[{rel:"DEPENDS_ON",toKind:"Domain",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"CONTAINS",toKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],inEdges:[{rel:"DEPENDS_ON",fromKind:"Domain",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."}],sampleCypher:`MATCH (n:Domain)-[:DEPENDS_ON]->(t:Domain)
RETURN n.name, n.display_name, n.domain_type, t.name
LIMIT 25`},{kind:"BoundedContext",pluralLabel:"Bounded Contexts",layerId:5,layerKey:"L5_logical",icon:"layers",order:2,idScheme:"{workspaceId}:bc:{contextKey}",purpose:"Represents a DDD Bounded Context in Level 5 (Logical Structure) that encapsulates semantic workloads, data stores, topics, and domain types.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The canonical bounded context name."},{name:"display_name",sourceName:"DisplayName",type:"string",description:"The human-readable display name of the bounded context."},{name:"domain_id",sourceName:"DomainId",type:"string",description:"The parent domain ID that owns this bounded context."},{name:"summary",sourceName:"Summary",type:"string",description:"A concise summary of the bounded context's business responsibility."},{name:"purity_percentage",sourceName:"PurityPercentage",type:"number",description:"Domain purity percentage (0-100)."},{name:"path",sourceName:"Path",type:"string",description:"Primary path associated with the bounded context."}],outEdges:[{rel:"DEPENDS_ON",toKind:"BoundedContext",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"CONTAINS",toKind:"Database",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Module",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Topic",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"DEFINES",toKind:"Type",category:"structural",description:"Indicates that an entity defines a particular property or configuration."},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns."}],inEdges:[{rel:"DEPENDS_ON",fromKind:"BoundedContext",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"CONTAINS",fromKind:"Domain",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:BoundedContext)-[:DEPENDS_ON]->(t:BoundedContext)
RETURN n.name, n.display_name, n.domain_id, t.name
LIMIT 25`},{kind:"Module",pluralLabel:"Software Modules",layerId:4,layerKey:"L4_semantic",icon:"package",order:0,idScheme:"{workspaceId}:{kindPrefix}:{moduleName}",purpose:"Abstract base software module encompassing executable workloads, shared libraries, and automated test suites.",isAbstract:!0,subtypes:["Workload","Library","TestSuite"],properties:[{name:"name",sourceName:"Name",type:"string",description:"The module name."},{name:"path",sourceName:"Path",type:"string",description:"The path of the module directory relative to the workspace."},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The project type or language."},{name:"role",sourceName:"Role",type:"string",description:"The primary semantic role of the module."},{name:"framework",sourceName:"Framework",type:"string",description:"The detected application, service, or test framework."}],outEdges:[{rel:"DEPENDS_ON",toKind:"Library",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"CONTAINS",toKind:"Cache",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Job",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Message",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Policy",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Transaction",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns."}],inEdges:[{rel:"TESTS",fromKind:"TestSuite",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies."},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Module)-[:DEPENDS_ON]->(t:Library)
RETURN n.name, n.project_type, n.role, t.name
LIMIT 25`},{kind:"Workload",pluralLabel:"Runtime Workloads",layerId:4,layerKey:"L4_semantic",icon:"server",order:1,idScheme:"{workspaceId}:{workloadPrefix}:{workloadName}",purpose:"Abstract executable runtime workload encompassing backend services, client applications, background workers, and CLI tools.",isAbstract:!0,extends:"Module",ancestors:["Module"],subtypes:["App","Service","Worker","CliTool"],properties:[{name:"name",sourceName:"Name",type:"string",description:"The module name.",inheritedFrom:"Module"},{name:"path",sourceName:"Path",type:"string",description:"The path of the module directory relative to the workspace.",inheritedFrom:"Module"},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The project type or language.",inheritedFrom:"Module"},{name:"role",sourceName:"Role",type:"string",description:"The primary semantic role of the module.",inheritedFrom:"Module"},{name:"framework",sourceName:"Framework",type:"string",description:"The detected application, service, or test framework.",inheritedFrom:"Module"}],outEdges:[{rel:"EXPOSES",toKind:"Job",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes."},{rel:"SERVICE_CALL",toKind:"ExternalService",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API."},{rel:"SERVICE_CALL",toKind:"Service",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API."},{rel:"SERVICE_CALL",toKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API."},{rel:"PUBLISHES_TO",toKind:"Topic",category:"data_flow",description:"Links a service or function to a message queue or topic it publishes messages or events to."},{rel:"USES_DB",toKind:"Database",category:"data_flow",description:"Links a project to a database catalog or instance it utilizes."},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"IMPLEMENTED_BY",toKind:"CloudResource",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."}],inEdges:[{rel:"SERVICE_CALL",fromKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API."},{rel:"DEPLOYS",fromKind:"CloudResource",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys."}],inheritedOutEdges:[{rel:"DEPENDS_ON",toKind:"Library",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Cache",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Job",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Message",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Policy",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Transaction",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.",inheritedFrom:"Module"}],inheritedInEdges:[{rel:"TESTS",fromKind:"TestSuite",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.",inheritedFrom:"Module"},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"}],sampleCypher:`MATCH (n:Workload)-[:EXPOSES]->(t:Job)
RETURN n.name, n.project_type, n.role, t.name
LIMIT 25`},{kind:"App",pluralLabel:"Applications",layerId:4,layerKey:"L4_semantic",icon:"browser",order:2,idScheme:"{workspaceId}:app:{appName}",purpose:"Represents a single-page application, web frontend, mobile client, or desktop app (e.g. React, Next.js, Vue, Angular, Electron).",extends:"Workload",ancestors:["Workload","Module"],properties:[{name:"name",sourceName:"Name",type:"string",description:"The module name.",inheritedFrom:"Module"},{name:"path",sourceName:"Path",type:"string",description:"The path of the module directory relative to the workspace.",inheritedFrom:"Module"},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The project type or language.",inheritedFrom:"Module"},{name:"role",sourceName:"Role",type:"string",description:"The primary semantic role of the module.",inheritedFrom:"Module"},{name:"framework",sourceName:"Framework",type:"string",description:"The detected application, service, or test framework.",inheritedFrom:"Module"}],outEdges:[],inEdges:[],inheritedOutEdges:[{rel:"EXPOSES",toKind:"Job",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"ExternalService",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"Service",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"PUBLISHES_TO",toKind:"Topic",category:"data_flow",description:"Links a service or function to a message queue or topic it publishes messages or events to.",inheritedFrom:"Workload"},{rel:"USES_DB",toKind:"Database",category:"data_flow",description:"Links a project to a database catalog or instance it utilizes.",inheritedFrom:"Workload"},{rel:"DEPENDS_ON",toKind:"Library",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it.",inheritedFrom:"Workload"},{rel:"IMPLEMENTED_BY",toKind:"CloudResource",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Workload"},{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Cache",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Job",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Message",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Policy",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Transaction",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.",inheritedFrom:"Module"}],inheritedInEdges:[{rel:"SERVICE_CALL",fromKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"DEPLOYS",fromKind:"CloudResource",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys.",inheritedFrom:"Workload"},{rel:"TESTS",fromKind:"TestSuite",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.",inheritedFrom:"Module"},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"}],sampleCypher:`MATCH (n:App)-[:EXPOSES]->(t:Job)
RETURN n.name, n.project_type, n.role, t.name
LIMIT 25`},{kind:"Service",pluralLabel:"Services",layerId:4,layerKey:"L4_semantic",icon:"server-process",order:3,idScheme:"{workspaceId}:s:{serviceName}",purpose:"Represents an executable backend service, microservice, or API daemon (e.g. ASP.NET Core Web API, NestJS, Express, Go HTTP server).",extends:"Workload",ancestors:["Workload","Module"],properties:[{name:"name",sourceName:"Name",type:"string",description:"The module name.",inheritedFrom:"Module"},{name:"path",sourceName:"Path",type:"string",description:"The path of the module directory relative to the workspace.",inheritedFrom:"Module"},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The project type or language.",inheritedFrom:"Module"},{name:"role",sourceName:"Role",type:"string",description:"The primary semantic role of the module.",inheritedFrom:"Module"},{name:"framework",sourceName:"Framework",type:"string",description:"The detected application, service, or test framework.",inheritedFrom:"Module"}],outEdges:[{rel:"CALLED_BY",toKind:"Function",category:"control_flow",description:"Links a service, external service, or database to the function that invokes or queries it."},{rel:"EXPOSES",toKind:"Endpoint",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes."}],inEdges:[{rel:"SERVICE_CALL",fromKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API."}],inheritedOutEdges:[{rel:"EXPOSES",toKind:"Job",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"ExternalService",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"Service",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"PUBLISHES_TO",toKind:"Topic",category:"data_flow",description:"Links a service or function to a message queue or topic it publishes messages or events to.",inheritedFrom:"Workload"},{rel:"USES_DB",toKind:"Database",category:"data_flow",description:"Links a project to a database catalog or instance it utilizes.",inheritedFrom:"Workload"},{rel:"DEPENDS_ON",toKind:"Library",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it.",inheritedFrom:"Workload"},{rel:"IMPLEMENTED_BY",toKind:"CloudResource",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Workload"},{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Cache",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Job",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Message",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Policy",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Transaction",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.",inheritedFrom:"Module"}],inheritedInEdges:[{rel:"SERVICE_CALL",fromKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"DEPLOYS",fromKind:"CloudResource",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys.",inheritedFrom:"Workload"},{rel:"TESTS",fromKind:"TestSuite",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.",inheritedFrom:"Module"},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"}],sampleCypher:`MATCH (n:Service)-[:CALLED_BY]->(t:Function)
RETURN n.name, n.project_type, n.role, t.name
LIMIT 25`},{kind:"Worker",pluralLabel:"Workers",layerId:4,layerKey:"L4_semantic",icon:"gear",order:4,idScheme:"{workspaceId}:w:{workerName}",purpose:"Represents a background job processor, queue consumer, or scheduled task (e.g. Hangfire, Celery, Worker Service).",extends:"Workload",ancestors:["Workload","Module"],properties:[{name:"name",sourceName:"Name",type:"string",description:"The module name.",inheritedFrom:"Module"},{name:"path",sourceName:"Path",type:"string",description:"The path of the module directory relative to the workspace.",inheritedFrom:"Module"},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The project type or language.",inheritedFrom:"Module"},{name:"role",sourceName:"Role",type:"string",description:"The primary semantic role of the module.",inheritedFrom:"Module"},{name:"framework",sourceName:"Framework",type:"string",description:"The detected application, service, or test framework.",inheritedFrom:"Module"}],outEdges:[{rel:"SUBSCRIBES_TO",toKind:"Topic",category:"data_flow",description:"Links a service or handler function to a message queue or topic it listens to or consumes events from."}],inEdges:[],inheritedOutEdges:[{rel:"EXPOSES",toKind:"Job",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"ExternalService",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"Service",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"PUBLISHES_TO",toKind:"Topic",category:"data_flow",description:"Links a service or function to a message queue or topic it publishes messages or events to.",inheritedFrom:"Workload"},{rel:"USES_DB",toKind:"Database",category:"data_flow",description:"Links a project to a database catalog or instance it utilizes.",inheritedFrom:"Workload"},{rel:"DEPENDS_ON",toKind:"Library",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it.",inheritedFrom:"Workload"},{rel:"IMPLEMENTED_BY",toKind:"CloudResource",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Workload"},{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Cache",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Job",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Message",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Policy",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Transaction",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.",inheritedFrom:"Module"}],inheritedInEdges:[{rel:"SERVICE_CALL",fromKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"DEPLOYS",fromKind:"CloudResource",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys.",inheritedFrom:"Workload"},{rel:"TESTS",fromKind:"TestSuite",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.",inheritedFrom:"Module"},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"}],sampleCypher:`MATCH (n:Worker)-[:SUBSCRIBES_TO]->(t:Topic)
RETURN n.name, n.project_type, n.role, t.name
LIMIT 25`},{kind:"CliTool",pluralLabel:"CLI Tools",layerId:4,layerKey:"L4_semantic",icon:"terminal",order:5,idScheme:"{workspaceId}:cli:{toolName}",purpose:"Represents a command-line tool, developer script, or administrative CLI utility.",extends:"Workload",ancestors:["Workload","Module"],properties:[{name:"name",sourceName:"Name",type:"string",description:"The module name.",inheritedFrom:"Module"},{name:"path",sourceName:"Path",type:"string",description:"The path of the module directory relative to the workspace.",inheritedFrom:"Module"},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The project type or language.",inheritedFrom:"Module"},{name:"role",sourceName:"Role",type:"string",description:"The primary semantic role of the module.",inheritedFrom:"Module"},{name:"framework",sourceName:"Framework",type:"string",description:"The detected application, service, or test framework.",inheritedFrom:"Module"}],outEdges:[],inEdges:[],inheritedOutEdges:[{rel:"EXPOSES",toKind:"Job",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"ExternalService",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"Service",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"SERVICE_CALL",toKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"PUBLISHES_TO",toKind:"Topic",category:"data_flow",description:"Links a service or function to a message queue or topic it publishes messages or events to.",inheritedFrom:"Workload"},{rel:"USES_DB",toKind:"Database",category:"data_flow",description:"Links a project to a database catalog or instance it utilizes.",inheritedFrom:"Workload"},{rel:"DEPENDS_ON",toKind:"Library",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it.",inheritedFrom:"Workload"},{rel:"IMPLEMENTED_BY",toKind:"CloudResource",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Workload"},{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Cache",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Job",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Message",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Policy",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Transaction",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.",inheritedFrom:"Module"}],inheritedInEdges:[{rel:"SERVICE_CALL",fromKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",inheritedFrom:"Workload"},{rel:"DEPLOYS",fromKind:"CloudResource",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys.",inheritedFrom:"Workload"},{rel:"TESTS",fromKind:"TestSuite",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.",inheritedFrom:"Module"},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"}],sampleCypher:`MATCH (n:CliTool)-[:EXPOSES]->(t:Job)
RETURN n.name, n.project_type, n.role, t.name
LIMIT 25`},{kind:"Library",pluralLabel:"Libraries & SDKs",layerId:4,layerKey:"L4_semantic",icon:"library",order:6,idScheme:"{workspaceId}:lib:{libraryName}",purpose:"Represents a shared library, utility module, DTO package, or domain contract reused across services.",extends:"Module",ancestors:["Module"],properties:[{name:"name",sourceName:"Name",type:"string",description:"The module name.",inheritedFrom:"Module"},{name:"path",sourceName:"Path",type:"string",description:"The path of the module directory relative to the workspace.",inheritedFrom:"Module"},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The project type or language.",inheritedFrom:"Module"},{name:"role",sourceName:"Role",type:"string",description:"The primary semantic role of the module.",inheritedFrom:"Module"},{name:"framework",sourceName:"Framework",type:"string",description:"The detected application, service, or test framework.",inheritedFrom:"Module"}],outEdges:[],inEdges:[{rel:"DEPENDS_ON",fromKind:"Module",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."}],inheritedOutEdges:[{rel:"DEPENDS_ON",toKind:"Library",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Cache",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Job",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Message",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Policy",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Transaction",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.",inheritedFrom:"Module"}],inheritedInEdges:[{rel:"TESTS",fromKind:"TestSuite",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.",inheritedFrom:"Module"},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"}],sampleCypher:`MATCH (n:Library)-[:DEPENDS_ON]->(t:Library)
RETURN n.name, n.project_type, n.role, t.name
LIMIT 25`},{kind:"TestSuite",pluralLabel:"Test Suites",layerId:4,layerKey:"L4_semantic",icon:"beaker",order:7,idScheme:"{workspaceId}:suite:{suiteName}",purpose:"Represents an automated test project, runner suite, or test module (e.g. NUnit/xUnit test project, Jest test suite, pytest suite).",extends:"Module",ancestors:["Module"],properties:[{name:"name",sourceName:"Name",type:"string",description:"The module name.",inheritedFrom:"Module"},{name:"path",sourceName:"Path",type:"string",description:"The path of the module directory relative to the workspace.",inheritedFrom:"Module"},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The project type or language.",inheritedFrom:"Module"},{name:"role",sourceName:"Role",type:"string",description:"The primary semantic role of the module.",inheritedFrom:"Module"},{name:"framework",sourceName:"Framework",type:"string",description:"The detected application, service, or test framework.",inheritedFrom:"Module"}],outEdges:[{rel:"TESTS",toKind:"Module",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies."}],inEdges:[],inheritedOutEdges:[{rel:"DEPENDS_ON",toKind:"Library",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",inheritedFrom:"Module"},{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Cache",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Job",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Message",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Policy",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"CONTAINS",toKind:"Transaction",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"},{rel:"OWNS",toKind:"Table",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.",inheritedFrom:"Module"}],inheritedInEdges:[{rel:"TESTS",fromKind:"TestSuite",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.",inheritedFrom:"Module"},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",inheritedFrom:"Module"}],sampleCypher:`MATCH (n:TestSuite)-[:TESTS]->(t:Module)
RETURN n.name, n.project_type, n.role, t.name
LIMIT 25`},{kind:"Endpoint",pluralLabel:"API & Message Endpoints (REST, gRPC, WS, MSG)",layerId:4,layerKey:"L4_semantic",icon:"radio-tower",order:10,idScheme:"{workspaceId}:ep:{httpMethod}:{routeTemplate}",purpose:"Represents an exposed external API or message contract endpoint (REST, gRPC, GraphQL, WebSocket, WCF, or Broker Consumer).",properties:[{name:"name",sourceName:"Name",type:"string",description:"The endpoint name (e.g. GET /api/orders, MSG:SubmitOrder)."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"http_method",sourceName:"HttpMethod",type:"string",description:"The HTTP Verb or contract verb (GET, POST, PUT, DELETE, ALL, MSG, WS, RPC)."},{name:"route_template",sourceName:"RouteTemplate",type:"string",description:"The declared route template or message contract name."},{name:"protocol",sourceName:"Protocol",type:"string",description:"The contract protocol (REST, gRPC, GraphQL, WS, WCF, MSG, RPC)."},{name:"is_anonymous",sourceName:"IsAnonymous",type:"boolean",description:"Whether endpoint allows unauthenticated anonymous access."},{name:"required_roles",sourceName:"RequiredRoles",type:"string",description:"Comma-separated required roles or permissions."},{name:"policies",sourceName:"Policies",type:"string",description:"Authorization policies guarding the endpoint."},{name:"request_type",sourceName:"RequestType",type:"string",description:"The request payload type (e.g. StartRideRequest, CreateOrderDto)."},{name:"response_type",sourceName:"ResponseType",type:"string",description:"The response payload type (e.g. RideDto, OrderResponse)."},{name:"operation_type",sourceName:"OperationType",type:"enum (OperationType)",description:"The operation type for GraphQL (Query, Mutation, Subscription) or gRPC (Unary, Streaming)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file declaring the endpoint."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed starting line number of the endpoint declaration."},{name:"line",sourceName:"Line",type:"integer",description:"1-indexed source line number of the route or contract mapping."},{name:"operation",sourceName:"Operation",type:"string",description:"Operation or handler action name associated with this endpoint."},{name:"evidence_kind",sourceName:"EvidenceKind",type:"string",description:"Extraction provenance kind (endpoint, grpc, graphql, ws, consumer)."},{name:"graphql_field",sourceName:"GraphqlField",type:"string",description:"Exposed GraphQL root field name when protocol is GraphQL."},{name:"graphql_sdl",sourceName:"IsGraphqlSdl",type:"boolean",description:"Indicates whether the endpoint was extracted from a GraphQL SDL schema."},{name:"status_code",sourceName:"StatusCode",type:"string",description:"Declared HTTP response status codes (e.g. 200, 201, 404)."},{name:"summary",sourceName:"Summary",type:"string",description:"OpenAPI / Swagger or docstring endpoint summary."},{name:"canonical_route",sourceName:"CanonicalRoute",type:"string",description:"Normalized canonical route template with typed parameter slots (e.g. /users/{id:uuid}/orders)."},{name:"canonical_shape",sourceName:"CanonicalShape",type:"string",description:"Structural canonical route shape for O(1) endpoint matching (e.g. /users/{}/orders)."}],outEdges:[{rel:"CALLS",toKind:"Function",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"EXPOSED_BY",toKind:"Function",category:"control_flow",description:"Links an entrypoint or endpoint to the type or function that exposes it."},{rel:"EXPOSED_BY",toKind:"Type",category:"control_flow",description:"Links an entrypoint or endpoint to the type or function that exposes it."},{rel:"GUARDED_BY",toKind:"Policy",category:"control_flow",description:"Links an Endpoint or CQRS Message contract to a Layer 4 authorization Policy or Guard."},{rel:"TRIGGERS",toKind:"Function",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"ATTRIBUTED_TO",toKind:"Database",category:"data_flow",description:"Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain."},{rel:"ATTRIBUTED_TO",toKind:"ExternalService",category:"data_flow",description:"Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain."},{rel:"ATTRIBUTED_TO",toKind:"Query",category:"data_flow",description:"Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain."},{rel:"PASSES_LITERAL",toKind:"CallLiteral",category:"data_flow",description:"Links a calling function or scope to a literal argument passed directly into an invocation."},{rel:"SUBSCRIBES_TO",toKind:"Topic",category:"data_flow",description:"Links a service or handler function to a message queue or topic it listens to or consumes events from."},{rel:"TARGETED_BY",toKind:"CallArgument",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",toKind:"Project",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARES",toKind:"Scope",category:"structural",description:"Indicates that a container entity declares a sub-entity."}],inEdges:[{rel:"CALLS_ENDPOINT",fromKind:"ExternalService",category:"control_flow",description:"Links an external API call to the target HTTP endpoint it invokes."},{rel:"EXPOSES",fromKind:"Service",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes."}],sampleCypher:`MATCH (n:Endpoint)-[:CALLS]->(t:Function)
RETURN n.name, n.http_method, n.route_template, t.name
LIMIT 25`},{kind:"Topic",pluralLabel:"Message Topics & Queues",layerId:4,layerKey:"L4_semantic",icon:"mail",order:11,idScheme:"{workspaceId}:top:{brokerType}:{topicName}",purpose:"Represents a message queue, event exchange, or topic boundary.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the topic or exchange."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"broker_type",sourceName:"BrokerType",type:"enum (BrokerType)",description:"The broker system type (rabbitmq, kafka, sqs, in-memory)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file declaring or referencing the topic."},{name:"line",sourceName:"Line",type:"integer",description:"1-indexed source line of the publish or subscribe site."},{name:"messaging_direction",sourceName:"MessagingDirection",type:"string",description:"Direction of broker interaction (publish, subscribe, both)."},{name:"scope",sourceName:"Scope",type:"string",description:"Broker scope or virtual host / namespace."},{name:"message_type",sourceName:"MessageType",type:"string",description:"Payload or event contract type published/consumed on this topic."},{name:"resource_type",sourceName:"ResourceType",type:"string",description:"IaC resource type when provisioned by Terraform or cloud templates."},{name:"provisioned_by",sourceName:"ProvisionedBy",type:"string",description:"IaC tool or engine provisioning this topic (e.g. terraform)."},{name:"canonical_topic",sourceName:"CanonicalTopic",type:"string",description:"Normalized canonical topic URI preserving provider namespace and topic name."},{name:"canonical_shape",sourceName:"CanonicalShape",type:"string",description:"Structural canonical topic shape for cross-service pub/sub matching."}],outEdges:[{rel:"PUBLISHED_BY",toKind:"Function",category:"data_flow",description:"Links a topic to the function that publishes to it."},{rel:"SUBSCRIBED_BY",toKind:"Function",category:"data_flow",description:"Links a topic to the function that subscribes to it."},{rel:"TARGETED_BY",toKind:"CallArgument",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"IMPLEMENTED_BY",toKind:"CloudResource",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"PUBLISHES_TO",fromKind:"Workload",category:"data_flow",description:"Links a service or function to a message queue or topic it publishes messages or events to."},{rel:"SUBSCRIBES_TO",fromKind:"Endpoint",category:"data_flow",description:"Links a service or handler function to a message queue or topic it listens to or consumes events from."},{rel:"SUBSCRIBES_TO",fromKind:"Worker",category:"data_flow",description:"Links a service or handler function to a message queue or topic it listens to or consumes events from."},{rel:"DEPLOYS",fromKind:"CloudResource",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys."},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Topic)-[:PUBLISHED_BY]->(t:Function)
RETURN n.name, n.broker_type, n.file_path, t.name
LIMIT 25`},{kind:"ExternalService",pluralLabel:"External Services & Resources",layerId:4,layerKey:"L4_semantic",icon:"globe",order:12,idScheme:"{workspaceId}:es:{protocol}:{host}",purpose:"Represents an external API, managed cloud resource, or remote service dependency outside the workspace (REST, gRPC, GraphQL, S3, Stripe, Auth0).",properties:[{name:"name",sourceName:"Name",type:"string",description:"Logical host or external client dependency name."},{name:"protocol",sourceName:"Protocol",type:"string",description:"Outbound transport protocol (HTTP, HTTPS, gRPC, GraphQL, WS, WCF)."},{name:"domain_or_service",sourceName:"DomainOrService",type:"string",description:"Target domain hostname or logical service identifier."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file issuing the outbound call."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed line number of the outbound client call."},{name:"base_url",sourceName:"BaseUrl",type:"string",description:"Configured base URL or service address."},{name:"url",sourceName:"Url",type:"string",description:"Resolved outbound request URL or path template."},{name:"config_key",sourceName:"ConfigKey",type:"string",description:"Configuration setting or environment variable supplying the host URL."},{name:"graphql_field",sourceName:"GraphqlField",type:"string",description:"Queried GraphQL field name on the remote service."},{name:"operation_type",sourceName:"OperationType",type:"string",description:"Remote operation kind (Query, Mutation, Unary, Streaming)."},{name:"method",sourceName:"Method",type:"string",description:"Outbound HTTP verb or RPC method name."},{name:"provider",sourceName:"Provider",type:"string",description:"Cloud platform or SaaS vendor hosting this external service (e.g. AWS, GCP, Azure, Stripe, Auth0)."},{name:"resource_role",sourceName:"ResourceRole",type:"string",description:"Operational role when representing a managed cloud resource (storage, secrets, auth, compute, cdn, ai)."},{name:"is_external",sourceName:"IsExternal",type:"boolean",description:"True when the target resolves outside workspace services."},{name:"canonical_route",sourceName:"CanonicalRoute",type:"string",description:"Normalized canonical outbound route template with typed parameter or literal slots (e.g. /users/{=42:int}/orders)."},{name:"canonical_shape",sourceName:"CanonicalShape",type:"string",description:"Structural canonical outbound route shape for O(1) endpoint matching (e.g. /users/{}/orders)."},{name:"target_kind",sourceName:"TargetKind",type:"enum (TargetRefKind)",description:"Resolution kind of the outbound target (concrete, relative_route, symbol_expr, template_expr, or dynamic for ArbitraryInternetResource)."}],outEdges:[{rel:"CALLED_BY",toKind:"Function",category:"control_flow",description:"Links a service, external service, or database to the function that invokes or queries it."},{rel:"CALLS_ENDPOINT",toKind:"Endpoint",category:"control_flow",description:"Links an external API call to the target HTTP endpoint it invokes."},{rel:"TRANSITIVELY_CALLS",toKind:"Function",category:"control_flow",description:"Links a downstream sink (query, database, external service, or cloud resource) back to functions that reach it transitively across the call graph."},{rel:"ACCESSED_BY",toKind:"Function",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",toKind:"Type",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"TARGETED_BY",toKind:"CallArgument",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"IMPLEMENTED_BY",toKind:"CloudResource",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",toKind:"Project",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"SERVICE_CALL",fromKind:"Workload",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API."},{rel:"ATTRIBUTED_TO",fromKind:"Endpoint",category:"data_flow",description:"Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain."},{rel:"DEPLOYS",fromKind:"CloudResource",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys."}],sampleCypher:`MATCH (n:ExternalService)-[:CALLED_BY]->(t:Function)
RETURN n.name, n.protocol, n.domain_or_service, t.name
LIMIT 25`},{kind:"Message",pluralLabel:"CQRS & Domain Messages",layerId:4,layerKey:"L4_semantic",icon:"mail",order:12,idScheme:"{workspaceId}:msg:{subKind}:{messageName}",purpose:"Represents a CQRS or application message contract (Query, Command, or Domain/Integration Event) handled via a mediator, bus, or domain dispatcher.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The message contract name (e.g. GetMyWalletQuery, CreateOrderCommand)."},{name:"path",sourceName:"Path",type:"string",description:"The workspace-relative path of the declaring file or handler file."},{name:"sub_kind",sourceName:"SubKind",type:"enum (OperationType)",description:"The semantic message role (query, command, event, notification)."},{name:"framework",sourceName:"Framework",type:"string",description:"Detected CQRS or messaging framework (e.g. mediatr, nestjs-cqrs, axon, symfony-messenger, spring, cqrs)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file declaring the message or handler."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed starting line number of the message declaration."}],outEdges:[{rel:"GUARDED_BY",toKind:"Policy",category:"control_flow",description:"Links an Endpoint or CQRS Message contract to a Layer 4 authorization Policy or Guard."},{rel:"TRIGGERS",toKind:"Function",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"IMPLEMENTED_BY",toKind:"Type",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"HANDLES_COMMAND",fromKind:"Function",category:"control_flow",description:"Links a command handler function to the Layer 4 CQRS Command message contract it executes."},{rel:"HANDLES_EVENT",fromKind:"Function",category:"control_flow",description:"Links an event or notification handler function to the Layer 4 Domain or Integration Event message contract it processes."},{rel:"HANDLES_QUERY",fromKind:"Function",category:"control_flow",description:"Links a query handler function to the Layer 4 CQRS Query message contract it executes."},{rel:"CONTAINS",fromKind:"Module",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Message)-[:GUARDED_BY]->(t:Policy)
RETURN n.name, n.sub_kind, n.framework, t.name
LIMIT 25`},{kind:"Cloud",pluralLabel:"Cloud Platforms & Vendors",layerId:4,layerKey:"L4_semantic",icon:"cloud",order:13,idScheme:"{workspaceId}:cloud:{provider}",purpose:"Represents a cloud platform, managed infrastructure provider, or SaaS vendor hosting external services, databases, brokers, or workloads (e.g. AWS, GCP, Azure, Cloudflare, Stripe, Supabase).",properties:[{name:"name",sourceName:"Name",type:"string",description:"Cloud platform or vendor display name (e.g. AWS, GCP, Azure, Cloudflare, Stripe)."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"provider",sourceName:"Provider",type:"string",description:"Normalized cloud or vendor identifier (aws, gcp, azure, cloudflare, stripe, auth0, supabase, firebase)."},{name:"region",sourceName:"Region",type:"string",description:"Configured cloud region when declared (e.g. us-east-1, europe-west1)."},{name:"category",sourceName:"Category",type:"string",description:"Vendor category (hyperscaler, saas, edge, managed_data)."}],outEdges:[{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"HOSTED_IN",fromKind:"CloudResource",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"HOSTED_IN",fromKind:"Database",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"HOSTED_IN",fromKind:"ExternalService",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"HOSTED_IN",fromKind:"Topic",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"HOSTED_IN",fromKind:"Workload",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."}],sampleCypher:`MATCH (n:Cloud)-[:DECLARED_IN]->(t:File)
RETURN n.name, n.provider, n.region, t.name
LIMIT 25`},{kind:"Policy",pluralLabel:"Authorization Policies & Guards",layerId:4,layerKey:"L4_semantic",icon:"lock",order:13,idScheme:"{workspaceId}:pol:{subKind}:{policyName}",purpose:"Represents an authentication, role, permission, guard, or explicit public-access security policy protecting endpoints and CQRS messages.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The policy, role, guard, or permission name (e.g. Authenticated, Admin, JwtAuthGuard, Anonymous)."},{name:"path",sourceName:"Path",type:"string",description:"The workspace-relative path of the declaring guard or endpoint file."},{name:"sub_kind",sourceName:"SubKind",type:"enum (PolicyKind)",description:"The authorization policy classification (authenticated, role, permission, custom_guard, anonymous)."},{name:"requirement",sourceName:"Requirement",type:"string",description:"Raw role, claim, SpEL expression, or permission requirement."},{name:"framework",sourceName:"Framework",type:"string",description:"Detected security framework (e.g. aspnetcore-auth, nestjs-guards, spring-security, fastapi-security)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file declaring or referencing the policy."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed starting line number of the policy declaration or guard."}],outEdges:[{rel:"ENFORCED_BY",toKind:"Function",category:"control_flow",description:"Links a Layer 4 authorization Policy to the guard or middleware function enforcing it."},{rel:"IMPLEMENTED_BY",toKind:"Type",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"GUARDED_BY",fromKind:"Endpoint",category:"control_flow",description:"Links an Endpoint or CQRS Message contract to a Layer 4 authorization Policy or Guard."},{rel:"GUARDED_BY",fromKind:"Message",category:"control_flow",description:"Links an Endpoint or CQRS Message contract to a Layer 4 authorization Policy or Guard."},{rel:"CONTAINS",fromKind:"Module",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Policy)-[:ENFORCED_BY]->(t:Function)
RETURN n.name, n.sub_kind, n.requirement, t.name
LIMIT 25`},{kind:"CloudResource",pluralLabel:"Cloud Resources",layerId:4,layerKey:"L4_semantic",icon:"cloud-upload",order:14,idScheme:"{workspaceId}:p:{relativeProjectDir}:cr:{resourceAddress}",purpose:"Represents a provisioned or referenced cloud infrastructure resource (e.g. RDS instance, SQS queue, S3 bucket, VPC, IAM role, KMS key, Kubernetes workload) hosted in a Cloud platform.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The canonical resource address or name (e.g. aws_s3_bucket.assets)."},{name:"resource_type",sourceName:"ResourceType",type:"string",description:"The provider resource type identifier (e.g. aws_s3_bucket, aws_db_instance, google_sql_database_instance)."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"provider",sourceName:"Provider",type:"string",description:"Cloud or infrastructure provider (e.g. aws, gcp, azure, kubernetes, digitalocean, cloudflare)."},{name:"resource_role",sourceName:"ResourceRole",type:"string",description:"Operational role of the cloud resource (database, messaging, storage, compute, network, security, secrets, cdn, dns, container, monitoring)."},{name:"mode",sourceName:"Mode",type:"string",description:"Declaration mode of the resource (managed or data)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file declaring the cloud resource."},{name:"line",sourceName:"Line",type:"integer",description:"1-indexed starting line number of the resource declaration."},{name:"line_end",sourceName:"LineEnd",type:"integer",description:"1-indexed ending line number of the resource declaration."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed starting line number of the resource declaration."},{name:"end_line",sourceName:"EndLine",type:"integer",description:"1-indexed ending line number of the resource declaration."}],outEdges:[{rel:"DEPENDS_ON",toKind:"CloudResource",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"DEPENDS_ON",toKind:"Member",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"DEPLOYS",toKind:"Database",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys."},{rel:"DEPLOYS",toKind:"ExternalService",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys."},{rel:"DEPLOYS",toKind:"Topic",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys."},{rel:"DEPLOYS",toKind:"Workload",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys."},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"DEPENDS_ON",fromKind:"CloudResource",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"IMPLEMENTED_BY",fromKind:"Database",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"IMPLEMENTED_BY",fromKind:"ExternalService",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"IMPLEMENTED_BY",fromKind:"Topic",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"IMPLEMENTED_BY",fromKind:"Workload",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."}],sampleCypher:`MATCH (n:CloudResource)-[:DEPENDS_ON]->(t:CloudResource)
RETURN n.name, n.resource_type, n.provider, t.name
LIMIT 25`},{kind:"Job",pluralLabel:"Scheduled Jobs & Workflows",layerId:4,layerKey:"L4_semantic",icon:"clock",order:14,idScheme:"{workspaceId}:job:{subKind}:{jobName}",purpose:"Represents a scheduled cron task, recurring background worker, queued job, or durable workflow/activity.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The scheduled job, task, or workflow name."},{name:"path",sourceName:"Path",type:"string",description:"The workspace-relative path of the declaring file."},{name:"sub_kind",sourceName:"SubKind",type:"enum (JobKind)",description:"The execution model of the job (cron, recurring, fire_and_forget, workflow, activity, background_worker)."},{name:"schedule_expr",sourceName:"ScheduleExpr",type:"string",description:"Cron expression or fixed interval specification when applicable."},{name:"queue",sourceName:"Queue",type:"string",description:"Target job queue or task routing key when applicable."},{name:"framework",sourceName:"Framework",type:"string",description:"Detected scheduler or workflow framework (e.g. spring-scheduled, hangfire, quartz, nestjs-schedule, celery, temporal)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file declaring the job."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed starting line number of the job handler."}],outEdges:[{rel:"TRIGGERS",toKind:"Function",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"EXPOSES",fromKind:"Workload",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes."},{rel:"CONTAINS",fromKind:"Module",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Job)-[:TRIGGERS]->(t:Function)
RETURN n.name, n.sub_kind, n.schedule_expr, t.name
LIMIT 25`},{kind:"Database",pluralLabel:"Databases & Storage",layerId:4,layerKey:"L4_semantic",icon:"database",order:20,idScheme:"{workspaceId}:db:{dbType}:{dbName}",purpose:"Represents a database server instance or catalog configured by a workload and containing one or more DbSchema namespaces.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The database engine or catalog name."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"db_type",sourceName:"DbType",type:"enum (DatabaseType)",description:"The database system type (sqlserver, postgres, sqlite, mongodb, neo4j)."},{name:"display_name",sourceName:"DisplayName",type:"string",description:"Human-readable database or catalog display name."},{name:"engine",sourceName:"Engine",type:"string",description:"Detected database engine (e.g. postgresql, sqlserver, sqlite, mysql, mongodb, redis)."},{name:"technology",sourceName:"Technology",type:"string",description:"ORM, driver, or client technology accessing the database (e.g. EF Core, Dapper, Prisma, TypeORM)."},{name:"schema",sourceName:"Schema",type:"string",description:"Physical database schema name when declared (e.g. public, dbo, billing)."},{name:"provider",sourceName:"Provider",type:"string",description:"Database driver or provider package identifier."},{name:"role",sourceName:"Role",type:"string",description:"Storage role classification (primary, cache, analytics, read-replica)."},{name:"config_key",sourceName:"ConfigKey",type:"string",description:"Configuration key or connection string name bound to this database."},{name:"from_config",sourceName:"FromConfig",type:"boolean",description:"Indicates whether the database connection was discovered from configuration files."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether this database instance is used exclusively in tests."},{name:"is_orm",sourceName:"IsOrm",type:"boolean",description:"Indicates whether access was inferred via an ORM entity/DbContext mapping."},{name:"resource_type",sourceName:"ResourceType",type:"string",description:"IaC resource type when provisioned by Terraform or cloud templates."},{name:"provisioned_by",sourceName:"ProvisionedBy",type:"string",description:"IaC tool or engine provisioning this database (e.g. terraform)."},{name:"canonical_dsn",sourceName:"CanonicalDsn",type:"string",description:"Normalized canonical database DSN address."},{name:"canonical_shape",sourceName:"CanonicalShape",type:"string",description:"Structural canonical database shape for cross-service database consolidation."}],outEdges:[{rel:"TARGETED_BY",toKind:"CallArgument",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"HOSTED_IN",toKind:"Cloud",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it."},{rel:"IMPLEMENTED_BY",toKind:"CloudResource",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"CONTAINS",toKind:"DbSchema",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"ATTRIBUTED_TO",fromKind:"Endpoint",category:"data_flow",description:"Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain."},{rel:"USES_DB",fromKind:"Workload",category:"data_flow",description:"Links a project to a database catalog or instance it utilizes."},{rel:"DEPLOYS",fromKind:"CloudResource",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys."},{rel:"CONTAINS",fromKind:"BoundedContext",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Database)-[:TARGETED_BY]->(t:CallArgument)
RETURN n.name, n.db_type, n.display_name, t.name
LIMIT 25`},{kind:"DbSchema",pluralLabel:"Database Schemas",layerId:4,layerKey:"L4_semantic",icon:"symbol-namespace",order:21,idScheme:"{workspaceId}:db:{dbType}:{dbName}:schema:{schemaName}",purpose:"Represents a logical or physical schema namespace within a database catalog owning tables, views, and stored procedures (e.g. public, dbo, billing, main).",properties:[{name:"name",sourceName:"Name",type:"string",description:"Database schema name (e.g. public, dbo, billing, main)."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"engine",sourceName:"Engine",type:"string",description:"Database engine owning this schema (e.g. PostgreSQL, SqlServer, SQLite)."},{name:"database_id",sourceName:"DatabaseId",type:"string",description:"URN of the parent Database catalog containing this schema."},{name:"is_default",sourceName:"IsDefault",type:"boolean",description:"True when synthesized for the engine's default schema (public, dbo, main)."}],outEdges:[{rel:"CONTAINS",toKind:"Procedure",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Table",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"CONTAINS",fromKind:"Database",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:DbSchema)-[:CONTAINS]->(t:Procedure)
RETURN n.name, n.engine, n.database_id, t.name
LIMIT 25`},{kind:"Table",pluralLabel:"Tables & Views",layerId:4,layerKey:"L4_semantic",icon:"table",order:22,idScheme:"{workspaceId}:tbl:{tableName}",purpose:"Represents a physical database table.",properties:[{name:"name",sourceName:"Name",type:"string",description:"Physical database table or view name."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"engine",sourceName:"Engine",type:"string",description:"Database engine hosting this table (e.g. postgresql, sqlserver, sqlite)."},{name:"schema",sourceName:"Schema",type:"string",description:"Database schema qualifying this table (e.g. dbo, public, core)."},{name:"entity",sourceName:"EntityName",type:"string",description:"Mapped ORM entity or domain model type name, if applicable."},{name:"sub_kind",sourceName:"SubKind",type:"string",description:"Specific relational object kind (e.g. table, view, materialized_view)."},{name:"columns",sourceName:"ColumnsJson",type:"string",description:"Compact JSON array describing table columns (name, type, pk, nullable, unique, fk)."},{name:"sensitivity",sourceName:"Sensitivity",type:"enum (DataSensitivity)",description:"Data sensitivity classification (public, internal, pii, pci, secret)."},{name:"canonical_table",sourceName:"CanonicalTable",type:"string",description:"Normalized canonical table address preserving schema and table name."},{name:"canonical_shape",sourceName:"CanonicalShape",type:"string",description:"Structural canonical table shape for SQL and ORM matching."}],outEdges:[{rel:"TRIGGERS",toKind:"Procedure",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"ACCESSED_BY",toKind:"Function",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",toKind:"Query",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",toKind:"Type",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"READS_FROM",toKind:"Table",category:"data_flow",description:"Links a query or workload to the table or cloud resource it reads from."},{rel:"TARGETED_BY",toKind:"CallArgument",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"IMPLEMENTED_BY",toKind:"Type",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"REFERENCES",toKind:"Table",category:"type_dependency",description:"Links a child database table to a parent table via a foreign key constraint."}],inEdges:[{rel:"READS_FROM",fromKind:"Procedure",category:"data_flow",description:"Links a query or workload to the table or cloud resource it reads from."},{rel:"READS_FROM",fromKind:"Query",category:"data_flow",description:"Links a query or workload to the table or cloud resource it reads from."},{rel:"READS_FROM",fromKind:"Table",category:"data_flow",description:"Links a query or workload to the table or cloud resource it reads from."},{rel:"WRITES_TO",fromKind:"Procedure",category:"data_flow",description:"Links a query or workload to the table or cloud resource it writes to."},{rel:"WRITES_TO",fromKind:"Query",category:"data_flow",description:"Links a query or workload to the table or cloud resource it writes to."},{rel:"DEPENDS_ON",fromKind:"Query",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"REFERENCES",fromKind:"Table",category:"type_dependency",description:"Links a child database table to a parent table via a foreign key constraint."},{rel:"CONTAINS",fromKind:"DbSchema",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"OWNS",fromKind:"BoundedContext",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns."},{rel:"OWNS",fromKind:"Module",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns."}],sampleCypher:`MATCH (n:Table)-[:TRIGGERS]->(t:Procedure)
RETURN n.name, n.engine, n.schema, t.name
LIMIT 25`},{kind:"Procedure",pluralLabel:"Stored Procedures",layerId:4,layerKey:"L4_semantic",icon:"database",order:23,idScheme:"{workspaceId}:proc:{procedureName}",purpose:"Represents a stored procedure in a database.",properties:[{name:"engine",sourceName:"Engine",type:"string",description:"Database engine hosting this routine (e.g. postgresql, sqlserver, mysql)."},{name:"schema",sourceName:"Schema",type:"string",description:"Database schema qualifying this routine (e.g. dbo, public)."},{name:"sub_kind",sourceName:"SubKind",type:"string",description:"Specific database routine kind (procedure, function, trigger)."},{name:"trigger_table",sourceName:"TriggerTable",type:"string",description:"Target table name that fires this trigger, if sub_kind is trigger."},{name:"trigger_event",sourceName:"TriggerEvent",type:"string",description:"Trigger timing and event (e.g. AFTER INSERT, BEFORE UPDATE)."}],outEdges:[{rel:"CALLS",toKind:"Procedure",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"ACCESSED_BY",toKind:"Function",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"READS_FROM",toKind:"Table",category:"data_flow",description:"Links a query or workload to the table or cloud resource it reads from."},{rel:"TARGETED_BY",toKind:"CallArgument",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"WRITES_TO",toKind:"Table",category:"data_flow",description:"Links a query or workload to the table or cloud resource it writes to."},{rel:"CONTAINS",toKind:"Query",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],inEdges:[{rel:"CALLS",fromKind:"Procedure",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"TRIGGERS",fromKind:"Table",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"CONTAINS",fromKind:"DbSchema",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Procedure)-[:CALLS]->(t:Procedure)
RETURN n.name, n.engine, n.schema, t.name
LIMIT 25`},{kind:"Cache",pluralLabel:"Caches & Regions",layerId:4,layerKey:"L4_semantic",icon:"zap",order:24,idScheme:"{workspaceId}:cache:{engine}:{regionOrKey}",purpose:"Represents an in-memory, distributed, or HTTP cache region/key with distinct read, write, and invalidation semantics.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The cache key prefix, region, or named cache store."},{name:"path",sourceName:"Path",type:"string",description:"The workspace-relative path of the declaring or primary accessing file."},{name:"sub_kind",sourceName:"SubKind",type:"enum (CacheEngine)",description:"The backing cache engine kind (memory, distributed, redis, memcached, hybrid, http_output)."},{name:"key_pattern",sourceName:"KeyPattern",type:"string",description:"Extracted cache key template or region name."},{name:"framework",sourceName:"Framework",type:"string",description:"Detected caching library or framework (e.g. stackexchange-redis, memory-cache, spring-cache, ioredis)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file referencing or configuring the cache."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed starting line number of the primary cache declaration or call."}],outEdges:[{rel:"ACCESSED_BY",toKind:"Function",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"INVALIDATES_CACHE",fromKind:"Function",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it evicts or deletes."},{rel:"READS_CACHE",fromKind:"Function",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it reads from."},{rel:"WRITES_CACHE",fromKind:"Function",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it populates or updates."},{rel:"CONTAINS",fromKind:"Module",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Cache)-[:ACCESSED_BY]->(t:Function)
RETURN n.name, n.sub_kind, n.key_pattern, t.name
LIMIT 25`},{kind:"Transaction",pluralLabel:"Transaction Boundaries",layerId:4,layerKey:"L4_semantic",icon:"shield-check",order:25,idScheme:"{workspaceId}:tx:{subKind}:{scopeName}",purpose:"Represents an explicit, declarative, ambient, or pipeline-behavior database transaction boundary.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The transaction boundary name (e.g. enclosing function or pipeline behavior)."},{name:"path",sourceName:"Path",type:"string",description:"The workspace-relative path of the declaring file."},{name:"sub_kind",sourceName:"SubKind",type:"enum (TransactionKind)",description:"How the transaction boundary is established (explicit, declarative, pipeline_behavior, ambient)."},{name:"is_read_only",sourceName:"IsReadOnly",type:"boolean",description:"Indicates whether the transaction is explicitly configured as read-only."},{name:"isolation_level",sourceName:"IsolationLevel",type:"string",description:"Configured transaction isolation level when specified."},{name:"framework",sourceName:"Framework",type:"string",description:"Detected transaction API or framework (e.g. efcore, spring-tx, typeorm, prisma, database-sql)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file declaring the transaction boundary."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed starting line number of the transaction boundary."}],outEdges:[{rel:"WRAPS",toKind:"Function",category:"control_flow",description:"Links a Layer 4 Transaction boundary to the root function or handler it wraps."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"EXECUTES_IN_TX",fromKind:"Function",category:"control_flow",description:"Links a function to an active Layer 4 database Transaction boundary under which it executes."},{rel:"CONTAINS",fromKind:"Module",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Transaction)-[:WRAPS]->(t:Function)
RETURN n.name, n.sub_kind, n.is_read_only, t.name
LIMIT 25`},{kind:"Query",pluralLabel:"SQL Queries",layerId:4,layerKey:"L4_semantic",icon:"search",order:30,idScheme:"{workspaceId}:q:{queryHash}",purpose:"Represents a SQL query.",properties:[{name:"name",sourceName:"Name",type:"string",description:"Short query identifier or operation summary."},{name:"query_text",sourceName:"QueryText",type:"string",description:"Extracted SQL or query statement text."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-indexed starting line number of the query in source."},{name:"verb",sourceName:"Verb",type:"string",description:"SQL DML/DDL verb (SELECT, INSERT, UPDATE, DELETE, MERGE, EXEC)."},{name:"operation",sourceName:"Operation",type:"string",description:"Normalized data access operation (read, write, schema)."},{name:"evidence_kind",sourceName:"EvidenceKind",type:"string",description:"Extraction provenance kind (query, orm, migration, procedure)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Workspace-relative source file path declaring the query."},{name:"line",sourceName:"Line",type:"integer",description:"1-indexed source line of the query call site."}],outEdges:[{rel:"TRANSITIVELY_CALLS",toKind:"Function",category:"control_flow",description:"Links a downstream sink (query, database, external service, or cloud resource) back to functions that reach it transitively across the call graph."},{rel:"ACCESSED_BY",toKind:"Function",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",toKind:"Type",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"READS_FROM",toKind:"Table",category:"data_flow",description:"Links a query or workload to the table or cloud resource it reads from."},{rel:"WRITES_TO",toKind:"Table",category:"data_flow",description:"Links a query or workload to the table or cloud resource it writes to."},{rel:"DEPENDS_ON",toKind:"Table",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"ACCESSED_BY",fromKind:"Table",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ATTRIBUTED_TO",fromKind:"Endpoint",category:"data_flow",description:"Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain."},{rel:"CONTAINS",fromKind:"Procedure",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:Query)-[:TRANSITIVELY_CALLS]->(t:Function)
RETURN n.name, n.query_text, n.start_line, t.name
LIMIT 25`},{kind:"Type",pluralLabel:"Types (Classes, Interfaces)",layerId:3,layerKey:"L3_syntactic",icon:"symbol-class",order:1,idScheme:"{workspaceId}:sym:{filePath}:Type:{name}:{line}",purpose:"Represents a type declaration (Class, Interface, Struct, Record, Enum, or Union type).",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the entity."},{name:"symbol",sourceName:"Symbol",type:"string",description:"A globally unique ID for this symbol scope."},{name:"file_path",sourceName:"FilePath",type:"string",description:"The relative path of the declaring file."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"The starting line number (1-indexed) of the declaration."},{name:"kind",sourceName:"TypeKind",type:"enum (TypeKind)",description:"The specific type kind (class, interface, struct, record, enum)."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether the type is declared within test code."},{name:"project_kind",sourceName:"ProjectKind",type:"enum (ProjectEntityKind)",description:"The architectural kind of the enclosing project."},{name:"project_name",sourceName:"ProjectName",type:"string",description:"The name of the enclosing project."},{name:"loc",sourceName:"Loc",type:"integer",description:"Lines of code span for this type declaration."},{name:"is_exported",sourceName:"IsExported",type:"boolean",description:"Indicates whether the type is publicly exported from its module."},{name:"extends",sourceName:"Extends",type:"string",description:"Declared base type or component inherited by this type."},{name:"implements",sourceName:"Implements",type:"string",description:"Declared interfaces implemented by this type."},{name:"attributes",sourceName:"Attributes",type:"string",description:"Comma-separated annotations, attributes, or decorators applied to this type."},{name:"is_external",sourceName:"IsExternal",type:"boolean",description:"True when the type represents an external imported base type or mixin declared in a dependency package or standard library."}],outEdges:[{rel:"CALLS",toKind:"Function",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"IMPLEMENTS",toKind:"Type",category:"control_flow",description:"Links a class/struct declaration to the interface it implements."},{rel:"PASSES_LITERAL",toKind:"CallLiteral",category:"data_flow",description:"Links a calling function or scope to a literal argument passed directly into an invocation."},{rel:"INHERITS_FROM",toKind:"Type",category:"type_dependency",description:"Links a class/interface to its base class or inherited interface."},{rel:"POTENTIAL_TYPE",toKind:"Type",category:"type_dependency",description:"Links a variable or parameter to concrete classes that implement its declared interface type."},{rel:"USES_TYPE",toKind:"Type",category:"type_dependency",description:"Links a calling function or type reference to the type it instantiates or references."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARES",toKind:"Type",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"HAS_MEMBER",toKind:"Member",category:"structural",description:"Links a type declaration to its declared member variables or fields."},{rel:"HAS_METHOD",toKind:"Function",category:"structural",description:"Links a type declaration to its declared methods or functions."},{rel:"DECLARED_IN",toKind:"Package",category:"structural",description:"Links an external imported base type (is_external=true, kind=imported) to the external Package that declares it."}],inEdges:[{rel:"CALLS",fromKind:"Function",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"EXPOSED_BY",fromKind:"Endpoint",category:"control_flow",description:"Links an entrypoint or endpoint to the type or function that exposes it."},{rel:"IMPLEMENTS",fromKind:"Type",category:"control_flow",description:"Links a class/struct declaration to the interface it implements."},{rel:"INSTANTIATES",fromKind:"Function",category:"control_flow",description:"Links a host component to a runtime UI or subsystem component it instantiates."},{rel:"ACCESSED_BY",fromKind:"ExternalService",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",fromKind:"Query",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",fromKind:"Table",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"IMPLEMENTED_BY",fromKind:"Message",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"IMPLEMENTED_BY",fromKind:"Policy",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"IMPLEMENTED_BY",fromKind:"Table",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"INHERITS_FROM",fromKind:"Type",category:"type_dependency",description:"Links a class/interface to its base class or inherited interface."},{rel:"OF_TYPE",fromKind:"Member",category:"type_dependency",description:"Links a member variable or field to its declared type."},{rel:"POTENTIAL_TYPE",fromKind:"Type",category:"type_dependency",description:"Links a variable or parameter to concrete classes that implement its declared interface type."},{rel:"USES_TYPE",fromKind:"Function",category:"type_dependency",description:"Links a calling function or type reference to the type it instantiates or references."},{rel:"USES_TYPE",fromKind:"Type",category:"type_dependency",description:"Links a calling function or type reference to the type it instantiates or references."},{rel:"DECLARES",fromKind:"Function",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"DECLARES",fromKind:"Type",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"DEFINES",fromKind:"BoundedContext",category:"structural",description:"Indicates that an entity defines a particular property or configuration."}],sampleCypher:`MATCH (n:Type)-[:CALLS]->(t:Function)
RETURN n.name, n.symbol, n.file_path, t.name
LIMIT 25`},{kind:"Function",pluralLabel:"Functions & Methods",layerId:3,layerKey:"L3_syntactic",icon:"symbol-method",order:2,idScheme:"{workspaceId}:sym:{filePath}:Function:{name}:{line}",purpose:"Represents a parsed method, function, subroutine, or procedure.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the entity."},{name:"symbol",sourceName:"Symbol",type:"string",description:"A globally unique ID for this symbol scope."},{name:"file_path",sourceName:"FilePath",type:"string",description:"The relative path of the declaring file."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"The starting line number (1-indexed) of the declaration."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether the function is declared within test code."},{name:"test_framework",sourceName:"TestFramework",type:"string",description:"Detected test runner or framework (e.g. xunit, nunit, mstest, jest, pytest, go-test, junit)."},{name:"project_kind",sourceName:"ProjectKind",type:"enum (ProjectEntityKind)",description:"The architectural kind of the enclosing project."},{name:"project_name",sourceName:"ProjectName",type:"string",description:"The name of the enclosing project."},{name:"loc",sourceName:"Loc",type:"integer",description:"Lines of code span for this function."},{name:"is_exported",sourceName:"IsExported",type:"boolean",description:"Indicates whether the function is publicly exported from its module."},{name:"is_module_init",sourceName:"IsModuleInit",type:"boolean",description:"Indicates whether this node represents top-level module initialization code."},{name:"is_async",sourceName:"IsAsync",type:"boolean",description:"Indicates whether the function is asynchronous."},{name:"is_unsafe",sourceName:"IsUnsafe",type:"boolean",description:"Indicates whether the function uses unsafe code blocks or modifiers."},{name:"visibility",sourceName:"Visibility",type:"string",description:"Declared visibility or access modifier of the function (e.g. public, private, remote)."},{name:"graphql_operation",sourceName:"GraphqlOperation",type:"string",description:"GraphQL client operation name or flag."},{name:"operation_type",sourceName:"OperationType",type:"string",description:"Operation type for GraphQL or RPC operations."},{name:"graphql_fields",sourceName:"GraphqlFields",type:"string",description:"Comma-separated GraphQL root selection fields."},{name:"attributes",sourceName:"Attributes",type:"string",description:"Comma-separated annotations, attributes, or decorators applied to this function."},{name:"cyclomatic_complexity",sourceName:"CyclomaticComplexity",type:"integer",description:"McCabe cyclomatic complexity of the function (1 + total decision points across nested scopes)."},{name:"cognitive_complexity",sourceName:"CognitiveComplexity",type:"integer",description:"Depth-weighted cognitive complexity score across nested control-flow scopes."},{name:"max_nesting_depth",sourceName:"MaxNestingDepth",type:"integer",description:"Maximum structural control-flow nesting depth inside the function."},{name:"max_loop_depth",sourceName:"MaxLoopDepth",type:"integer",description:"Maximum loop nesting depth inside the function (0 = no loops, 1 = O(N), 2 = O(N^2))."},{name:"loop_await_count",sourceName:"LoopAwaitCount",type:"integer",description:"Total number of await suspension points executed inside loop scopes of this function."},{name:"effective_loop_depth",sourceName:"EffectiveLoopDepth",type:"integer",description:"Maximum intra-procedural polynomial loop order inside the function, discounting constant-bounded loops and counting linear collection scans inside loops."},{name:"loop_linear_scan_count",sourceName:"LoopLinearScanCount",type:"integer",description:"Total number of linear collection scan calls (e.g. FirstOrDefault, Any, Where, List.Contains) executed inside non-bounded loops of this function."},{name:"has_unpartitioned_loop",sourceName:"HasUnpartitionedLoop",type:"boolean",description:"Indicates whether the function directly iterates over an unpartitioned lookup dictionary or workspace-wide collection."},{name:"caller_loop_depth",sourceName:"CallerLoopDepth",type:"integer",description:"Maximum non-recursive loop nesting depth accumulated along incoming CALLS paths in the condensation DAG."},{name:"transitive_loop_depth",sourceName:"TransitiveLoopDepth",type:"integer",description:"Inter-procedural polynomial complexity order (caller_loop_depth + effective_loop_depth) across non-recursive CALLS chains."},{name:"string_literal_count",sourceName:"StringLiteralCount",type:"integer",description:"Total number of string literals inside the function body."},{name:"string_match_arms",sourceName:"StringMatchArms",type:"integer",description:"Number of string literal patterns across switch/match arms inside the function body."}],outEdges:[{rel:"CALLS",toKind:"Function",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"CALLS",toKind:"Type",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"EXECUTES_IN_TX",toKind:"Transaction",category:"control_flow",description:"Links a function to an active Layer 4 database Transaction boundary under which it executes."},{rel:"HANDLES_COMMAND",toKind:"Message",category:"control_flow",description:"Links a command handler function to the Layer 4 CQRS Command message contract it executes."},{rel:"HANDLES_EVENT",toKind:"Message",category:"control_flow",description:"Links an event or notification handler function to the Layer 4 Domain or Integration Event message contract it processes."},{rel:"HANDLES_QUERY",toKind:"Message",category:"control_flow",description:"Links a query handler function to the Layer 4 CQRS Query message contract it executes."},{rel:"IMPLEMENTS",toKind:"EntryPoint",category:"control_flow",description:"Links a class/struct declaration to the interface it implements."},{rel:"INSTANTIATES",toKind:"EntryPoint",category:"control_flow",description:"Links a host component to a runtime UI or subsystem component it instantiates."},{rel:"INSTANTIATES",toKind:"Function",category:"control_flow",description:"Links a host component to a runtime UI or subsystem component it instantiates."},{rel:"INSTANTIATES",toKind:"Type",category:"control_flow",description:"Links a host component to a runtime UI or subsystem component it instantiates."},{rel:"HAS_PARAMETER",toKind:"Parameter",category:"data_flow",description:"Links a function or method to one of its semantically colored parameters."},{rel:"INVALIDATES_CACHE",toKind:"Cache",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it evicts or deletes."},{rel:"PASSES_ARGUMENT",toKind:"CallArgument",category:"data_flow",description:"Links a calling function or scope to a semantically colored call argument."},{rel:"PASSES_LITERAL",toKind:"CallLiteral",category:"data_flow",description:"Links a calling function or scope to a literal argument passed directly into an invocation."},{rel:"READS_CACHE",toKind:"Cache",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it reads from."},{rel:"WRITES_CACHE",toKind:"Cache",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it populates or updates."},{rel:"USES_TYPE",toKind:"Type",category:"type_dependency",description:"Links a calling function or type reference to the type it instantiates or references."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARES",toKind:"Function",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"DECLARES",toKind:"Member",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"DECLARES",toKind:"Scope",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"DECLARES",toKind:"Type",category:"structural",description:"Indicates that a container entity declares a sub-entity."}],inEdges:[{rel:"CALLED_BY",fromKind:"ExternalService",category:"control_flow",description:"Links a service, external service, or database to the function that invokes or queries it."},{rel:"CALLED_BY",fromKind:"Service",category:"control_flow",description:"Links a service, external service, or database to the function that invokes or queries it."},{rel:"CALLS",fromKind:"Endpoint",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"CALLS",fromKind:"Function",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"CALLS",fromKind:"Scope",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"CALLS",fromKind:"Type",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"ENFORCED_BY",fromKind:"Policy",category:"control_flow",description:"Links a Layer 4 authorization Policy to the guard or middleware function enforcing it."},{rel:"EXPOSED_BY",fromKind:"Endpoint",category:"control_flow",description:"Links an entrypoint or endpoint to the type or function that exposes it."},{rel:"INSTANTIATES",fromKind:"Function",category:"control_flow",description:"Links a host component to a runtime UI or subsystem component it instantiates."},{rel:"TRANSITIVELY_CALLS",fromKind:"ExternalService",category:"control_flow",description:"Links a downstream sink (query, database, external service, or cloud resource) back to functions that reach it transitively across the call graph."},{rel:"TRANSITIVELY_CALLS",fromKind:"Query",category:"control_flow",description:"Links a downstream sink (query, database, external service, or cloud resource) back to functions that reach it transitively across the call graph."},{rel:"TRIGGERS",fromKind:"Endpoint",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"TRIGGERS",fromKind:"Job",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"TRIGGERS",fromKind:"Message",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"WRAPS",fromKind:"Transaction",category:"control_flow",description:"Links a Layer 4 Transaction boundary to the root function or handler it wraps."},{rel:"ACCESSED_BY",fromKind:"Cache",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",fromKind:"ExternalService",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",fromKind:"Member",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",fromKind:"Procedure",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",fromKind:"Query",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"ACCESSED_BY",fromKind:"Table",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"PUBLISHED_BY",fromKind:"Topic",category:"data_flow",description:"Links a topic to the function that publishes to it."},{rel:"SUBSCRIBED_BY",fromKind:"Topic",category:"data_flow",description:"Links a topic to the function that subscribes to it."},{rel:"DECLARES",fromKind:"Function",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"HAS_METHOD",fromKind:"Type",category:"structural",description:"Links a type declaration to its declared methods or functions."}],sampleCypher:`MATCH (n:Function)-[:CALLS]->(t:Function)
RETURN n.name, n.symbol, n.file_path, t.name
LIMIT 25`},{kind:"Member",pluralLabel:"Members & Fields",layerId:3,layerKey:"L3_syntactic",icon:"symbol-field",order:3,idScheme:"{workspaceId}:sym:{filePath}:Member:{name}:{line}",purpose:"Represents a declared field, property, parameter, or local variable.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the entity."},{name:"symbol",sourceName:"Symbol",type:"string",description:"A globally unique ID for this symbol scope."},{name:"file_path",sourceName:"FilePath",type:"string",description:"The relative path of the declaring file."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"The starting line number (1-indexed) of the declaration."},{name:"kind",sourceName:"MemberKind",type:"enum (MemberKind)",description:"The specific member kind (field, property, parameter, variable)."},{name:"data_type",sourceName:"DataType",type:"string",description:"The declared data type of the member."},{name:"parameter_index",sourceName:"ParameterIndex",type:"integer",description:"0-based formal parameter index when the member is a function parameter."},{name:"variable_type",sourceName:"VariableClassification",type:"string",description:"Variable classification tags (e.g. parameter, config, etl, constant, global, property, field)."},{name:"initializer_expression",sourceName:"InitializerExpression",type:"string",description:"Bounded initializer expression text."},{name:"is_constant",sourceName:"IsConstant",type:"boolean",description:"Indicates whether the member is a compile-time or immutable constant."},{name:"is_static",sourceName:"IsStatic",type:"boolean",description:"Indicates whether the member is declared static or module-global (shared across instances)."},{name:"attributes",sourceName:"Attributes",type:"string",description:"Comma-separated annotations, attributes, or decorators applied to this member."},{name:"string_literal_count",sourceName:"StringLiteralCount",type:"integer",description:"Total number of string literals inside this member's initializer (e.g. hardcoded lookup arrays)."}],outEdges:[{rel:"ACCESSED_BY",toKind:"Function",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it."},{rel:"OF_TYPE",toKind:"Type",category:"type_dependency",description:"Links a member variable or field to its declared type."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"DEPENDS_ON",fromKind:"CloudResource",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"DECLARES",fromKind:"Function",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"HAS_MEMBER",fromKind:"Type",category:"structural",description:"Links a type declaration to its declared member variables or fields."}],sampleCypher:`MATCH (n:Member)-[:ACCESSED_BY]->(t:Function)
RETURN n.name, n.symbol, n.file_path, t.name
LIMIT 25`},{kind:"Parameter",pluralLabel:"Semantic Parameters",layerId:3,layerKey:"L3_syntactic",icon:"symbol-parameter",order:38,idScheme:"{workspaceId}:param:{functionSymbol}:{index}:{name}",purpose:"Represents a semantically colored function or method parameter that flows into an architectural sink.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The parameter identifier name."},{name:"function_symbol",sourceName:"FunctionSymbol",type:"string",description:"The symbol ID of the declaring function or method."},{name:"index",sourceName:"ParamIndex",type:"integer",description:"The 0-indexed position of the parameter in the function signature."},{name:"data_type",sourceName:"DataType",type:"string",description:"The declared parameter type annotation, if present."},{name:"file_path",sourceName:"FilePath",type:"string",description:"The relative file path of the declaring function."},{name:"line",sourceName:"Line",type:"integer",description:"The 1-indexed declaration line number."},{name:"nature",sourceName:"Nature",type:"enum (ParameterNature)",description:"The semantic nature inferred from intra- or inter-procedural sink usage."},{name:"sink_callee",sourceName:"SinkCallee",type:"string",description:"The primary sink callee that determined the parameter's semantic nature."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether the parameter belongs to test code."},{name:"project_kind",sourceName:"ProjectKind",type:"enum (ProjectEntityKind)",description:"The architectural kind of the enclosing project."},{name:"project_name",sourceName:"ProjectName",type:"string",description:"The name of the enclosing project."}],outEdges:[{rel:"FLOWS_TO",toKind:"CallArgument",category:"data_flow",description:"Traces semantic dataflow between call arguments and parameters across intra- and inter-procedural hops."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"FLOWS_TO",fromKind:"CallArgument",category:"data_flow",description:"Traces semantic dataflow between call arguments and parameters across intra- and inter-procedural hops."},{rel:"HAS_PARAMETER",fromKind:"Function",category:"data_flow",description:"Links a function or method to one of its semantically colored parameters."}],sampleCypher:`MATCH (n:Parameter)-[:FLOWS_TO]->(t:CallArgument)
RETURN n.name, n.function_symbol, n.index, t.name
LIMIT 25`},{kind:"CallArgument",pluralLabel:"Semantic Arguments",layerId:3,layerKey:"L3_syntactic",icon:"symbol-variable",order:39,idScheme:"{workspaceId}:arg:{filePath}:{line}:{col}:{slot}",purpose:"Represents a semantically colored invocation argument sliced backward to its provenance origin.",properties:[{name:"name",sourceName:"Name",type:"string",description:"Display label or slot representation of the argument."},{name:"callee",sourceName:"Callee",type:"string",description:"The method, function, or constructor being invoked."},{name:"arg_index",sourceName:"ArgIndex",type:"integer",description:"The 0-indexed positional slot of the argument."},{name:"property_key",sourceName:"PropertyKey",type:"string",description:"The object property key when passed via an options object (e.g. sql, text, url, topic)."},{name:"raw_expression",sourceName:"RawExpression",type:"string",description:"The syntactic expression passed at the call site."},{name:"resolved_value",sourceName:"ResolvedValue",type:"string",description:"The concrete value resolved via backward constant/template slicing, if determinable."},{name:"nature",sourceName:"Nature",type:"enum (ParameterNature)",description:"The semantic nature of the argument slot."},{name:"provenance",sourceName:"Provenance",type:"enum (ArgumentProvenance)",description:"Where the argument's value originates (InternalConstant, CallerParameter, ConfigOrEnv, MemberOrField, etc.)."},{name:"expression_role",sourceName:"Role",type:"enum (ExpressionRole)",description:"How the expression participates in constructing the argument value."},{name:"value_kind",sourceName:"ValueKind",type:"enum (ConstantValueKind)",description:"Fine-grained classification of the resolved constant or template value."},{name:"file_path",sourceName:"FilePath",type:"string",description:"The relative file path where the call occurs."},{name:"line",sourceName:"Line",type:"integer",description:"The 1-indexed line number of the call argument."},{name:"origin_file",sourceName:"OriginFile",type:"string",description:"The relative file path where the value was originally defined, if distinct."},{name:"origin_line",sourceName:"OriginLine",type:"integer",description:"The 1-indexed line number where the value was originally defined."},{name:"origin_symbol",sourceName:"OriginSymbol",type:"string",description:"The variable, constant, field, parameter, or config key from which the value originated."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether the call occurs within test code."},{name:"project_kind",sourceName:"ProjectKind",type:"enum (ProjectEntityKind)",description:"The architectural kind of the enclosing project."},{name:"project_name",sourceName:"ProjectName",type:"string",description:"The name of the enclosing project."}],outEdges:[{rel:"FLOWS_TO",toKind:"Parameter",category:"data_flow",description:"Traces semantic dataflow between call arguments and parameters across intra- and inter-procedural hops."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"FLOWS_TO",fromKind:"Parameter",category:"data_flow",description:"Traces semantic dataflow between call arguments and parameters across intra- and inter-procedural hops."},{rel:"PASSES_ARGUMENT",fromKind:"Function",category:"data_flow",description:"Links a calling function or scope to a semantically colored call argument."},{rel:"TARGETED_BY",fromKind:"Database",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"TARGETED_BY",fromKind:"Endpoint",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"TARGETED_BY",fromKind:"ExternalService",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"TARGETED_BY",fromKind:"Procedure",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"TARGETED_BY",fromKind:"Table",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."},{rel:"TARGETED_BY",fromKind:"Topic",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it."}],sampleCypher:`MATCH (n:CallArgument)-[:FLOWS_TO]->(t:Parameter)
RETURN n.name, n.callee, n.arg_index, t.name
LIMIT 25`},{kind:"CallLiteral",pluralLabel:"Call Literals",layerId:3,layerKey:"L3_syntactic",icon:"quote",order:40,idScheme:"{workspaceId}:lit:{filePath}:{line}:{col}",purpose:"Represents a raw literal argument passed directly into a method or constructor invocation.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name or representation of the literal argument."},{name:"value",sourceName:"Value",type:"string",description:"The raw string value of the literal."},{name:"callee",sourceName:"Callee",type:"string",description:"The method or callee being invoked."},{name:"arg_index",sourceName:"ArgIndex",type:"integer",description:"The index of the argument (0-indexed)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"The relative file path where the call occurs."},{name:"line",sourceName:"Line",type:"integer",description:"The 1-indexed line number of the argument."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether the call occurs within test code."},{name:"project_kind",sourceName:"ProjectKind",type:"enum (ProjectEntityKind)",description:"The architectural kind of the enclosing project."},{name:"project_name",sourceName:"ProjectName",type:"string",description:"The name of the enclosing project."},{name:"role",sourceName:"Role",type:"string",description:"The semantic role of the literal argument (e.g. Business, Routing, ParamBinding, Config, Logging, QueryBuilder, DI)."},{name:"is_decorator",sourceName:"IsDecorator",type:"boolean",description:"Indicates whether the literal argument occurs within a decorator or attribute."},{name:"nature",sourceName:"Nature",type:"enum (ParameterNature)",description:"The semantic nature of the parameter/argument (e.g. SqlQuery, UrlOrRoute, ConnectionString, FilePath)."}],outEdges:[{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"PASSES_LITERAL",fromKind:"Endpoint",category:"data_flow",description:"Links a calling function or scope to a literal argument passed directly into an invocation."},{rel:"PASSES_LITERAL",fromKind:"Function",category:"data_flow",description:"Links a calling function or scope to a literal argument passed directly into an invocation."},{rel:"PASSES_LITERAL",fromKind:"Type",category:"data_flow",description:"Links a calling function or scope to a literal argument passed directly into an invocation."}],sampleCypher:`MATCH (n:CallLiteral)-[:DECLARED_IN]->(t:File)
RETURN n.name, n.value, n.callee, t.name
LIMIT 25`},{kind:"Scope",pluralLabel:"Control & Resource Scopes",layerId:3,layerKey:"L3_syntactic",icon:"shield-alert",order:41,idScheme:"{workspaceId}:scope:{filePath}:{kind}:{line}:{col}",purpose:"Represents a lexical, control-flow, or resource-management scope block (try, catch, finally, loop, branch, resource/using/defer, lock, unsafe, task_spawn).",properties:[{name:"name",sourceName:"Name",type:"string",description:"The identifier or descriptor of the scope."},{name:"kind",sourceName:"ScopeKind",type:"enum (ScopeKind)",description:"The strongly-typed kind of the scope (try, catch, finally, loop, branch, resource, lock, unsafe, task_spawn)."},{name:"target_type",sourceName:"TargetType",type:"string",description:"The declared exception type, resource type, or lock target associated with this scope, if specified."},{name:"file_path",sourceName:"FilePath",type:"string",description:"The relative file path where the scope occurs."},{name:"line",sourceName:"Line",type:"integer",description:"The 1-indexed line number where the scope starts."},{name:"exception_type",sourceName:"ExceptionType",type:"string",description:"The declared exception type caught by a catch scope (alias of target_type)."},{name:"depth",sourceName:"Depth",type:"integer",description:"The 1-indexed structural nesting depth of the scope inside its enclosing function."},{name:"loop_depth",sourceName:"LoopDepth",type:"integer",description:"The nesting depth of enclosing loops at this scope (0 = outside loops, 1 = O(N), 2 = O(N^2))."},{name:"await_count",sourceName:"AwaitCount",type:"integer",description:"The number of await or asynchronous suspension points inside this scope."},{name:"branch_count",sourceName:"BranchCount",type:"integer",description:"The number of branching predicates or decision points contributed by this scope."},{name:"linear_scan_count",sourceName:"LinearScanCount",type:"integer",description:"The number of disguised O(N) linear collection scans (e.g. FirstOrDefault, Any, Where, Find, List.Contains) inside this scope."},{name:"effective_loop_depth",sourceName:"EffectiveLoopDepth",type:"integer",description:"Effective polynomial loop nesting depth of this scope after discounting constant-bounded loops and adding disguised linear scans."},{name:"loop_source",sourceName:"LoopSource",type:"enum (LoopSourceKind)",description:"Classification of the iterated source for loop scopes (Bounded, Partitioned, Collection, Unpartitioned)."},{name:"is_async",sourceName:"IsAsync",type:"boolean",description:"Indicates whether the scope uses asynchronous iteration or disposal (e.g. await using, for await)."},{name:"is_empty",sourceName:"IsEmpty",type:"boolean",description:"Indicates whether the scope body contains no executable statements."},{name:"has_comment",sourceName:"HasComment",type:"boolean",description:"Indicates whether an empty scope block contains an explanatory comment."},{name:"statement_count",sourceName:"StatementCount",type:"integer",description:"The number of executable statements inside the scope body."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether the scope occurs within test code."},{name:"project_kind",sourceName:"ProjectKind",type:"enum (ProjectEntityKind)",description:"The architectural kind of the enclosing project."},{name:"project_name",sourceName:"ProjectName",type:"string",description:"The name of the enclosing project."}],outEdges:[{rel:"CALLS",toKind:"Function",category:"control_flow",description:"Links a calling function to the function it directly invokes."},{rel:"CONTAINS",toKind:"Scope",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"CONTAINS",fromKind:"Scope",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"DECLARES",fromKind:"Endpoint",category:"structural",description:"Indicates that a container entity declares a sub-entity."},{rel:"DECLARES",fromKind:"Function",category:"structural",description:"Indicates that a container entity declares a sub-entity."}],sampleCypher:`MATCH (n:Scope)-[:CALLS]->(t:Function)
RETURN n.name, n.kind, n.target_type, t.name
LIMIT 25`},{kind:"Project",pluralLabel:"Projects",layerId:2,layerKey:"L2_boundaries",icon:"project",order:1,idScheme:"{workspaceId}:p:{relativeProjectDir}:",purpose:"Represents a buildable/compilable module or package directory (e.g. C# project, Go module, TS library, Python package).",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the entity."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"project_type",sourceName:"ProjectType",type:"enum (ProjectLanguage)",description:"The language/signature identifier (e.g. 'csharp', 'go', 'python', 'typescript')."},{name:"language",sourceName:"Language",type:"string",description:"The programming language (e.g. 'csharp', 'go', 'python', 'typescript')."},{name:"kind",sourceName:"KindValue",type:"string",description:"The physical entity classification kind (e.g. Service, App, Worker, FunctionApp, Library, DatabaseMigration, Test)."},{name:"role",sourceName:"Role",type:"string",description:"Architectural role of the project (e.g. Service, SharedLibrary, FrontendApp, Worker, CliTool, Test)."},{name:"archetype",sourceName:"Archetype",type:"enum (ProjectArchetype)",description:"Architectural archetype of the project (e.g. PureUtility, ClientUi, CliTool, Framework, BackendService, DatabaseDriver, NativeAddon)."},{name:"primary_role",sourceName:"PrimaryRole",type:"string",description:"Primary architectural role of the project (e.g. WebService, Scheduler, WorkerService, SharedLibrary, FrontendFramework, CliFramework, TestFramework)."},{name:"framework",sourceName:"Framework",type:"string",description:"Detected primary framework of the project."},{name:"entity_type",sourceName:"EntityType",type:"string",description:"Normalized semantic entity type (app, service, worker, cli, test, library)."},{name:"external_apis",sourceName:"ExternalApis",type:"string",description:"Comma-separated external APIs or SDKs used by this project."},{name:"package_name",sourceName:"PackageName",type:"string",description:"Package name declared in the project manifest."},{name:"package_version",sourceName:"PackageVersion",type:"string",description:"Package version declared in the project manifest."},{name:"main_file",sourceName:"MainFile",type:"string",description:"Main entry file declared in the project manifest."},{name:"module_file",sourceName:"ModuleFile",type:"string",description:"ESM module entry file declared in the project manifest."},{name:"description",sourceName:"Description",type:"string",description:"Project description from manifest."},{name:"is_library",sourceName:"IsLibrary",type:"boolean",description:"Indicates whether the project is a shared library rather than an executable application."},{name:"entity_kind",sourceName:"EntityKind",type:"enum (ProjectEntityKind)",description:"The physical entity classification (e.g. Service, App, Worker, FunctionApp, Library, DatabaseMigration, Test)."},{name:"sub_kind",sourceName:"SubKind",type:"enum (ProjectEntitySubKind)",description:"Sub-classification for apps (e.g. None, Web, Mobile, Desktop, Cli)."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether this project is a test project."},{name:"project_kind",sourceName:"ProjectKind",type:"enum (ProjectEntityKind)",description:"The physical entity classification kind."}],outEdges:[{rel:"HAS_ENTRYPOINT",toKind:"EntryPoint",category:"control_flow",description:"Links an executable ProjectNode to its binary or process EntryPointNode."},{rel:"SERVICE_CALL",toKind:"Project",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API."},{rel:"DEPENDS_ON",toKind:"Package",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"DEPENDS_ON",toKind:"Project",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"PRODUCES",toKind:"Package",category:"type_dependency",description:"Indicates that a library project builds and produces a package."},{rel:"USES_GIT",toKind:"GitSettings",category:"type_dependency",description:"Links the workspace to its repository configuration."},{rel:"CONTAINS",toKind:"EntryPoint",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"File",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Project",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"LOCATED_IN",toKind:"Folder",category:"structural",description:"Links a project to the physical folder or files structure where it is located."}],inEdges:[{rel:"SERVICE_CALL",fromKind:"Project",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API."},{rel:"DEPENDS_ON",fromKind:"Project",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"IMPLEMENTED_BY",fromKind:"Module",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"IMPLEMENTED_BY",fromKind:"Package",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"PRODUCES",fromKind:"Package",category:"type_dependency",description:"Indicates that a library project builds and produces a package."},{rel:"BELONGS_TO",fromKind:"EntryPoint",category:"structural",description:"Links an entity to its parent project or container."},{rel:"CONTAINS",fromKind:"Project",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"DECLARED_IN",fromKind:"Endpoint",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"ExternalService",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],sampleCypher:`MATCH (n:Project)-[:HAS_ENTRYPOINT]->(t:EntryPoint)
RETURN n.name, n.project_type, n.language, t.name
LIMIT 25`},{kind:"EntryPoint",pluralLabel:"Entry Points",layerId:2,layerKey:"L2_boundaries",icon:"zap",order:2,idScheme:"{workspaceId}:entry:{entryType}:{name}",purpose:"Represents the binary, process, or bundle bootstrap entry point of an executable project (e.g. Program.Main, func main, __main__, index.tsx root mount).",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the binary or process entry point."},{name:"path",sourceName:"Path",type:"string",description:"The path of the entry point file relative to its parent container."},{name:"entry_type",sourceName:"EntryType",type:"enum (EntryPointType)",description:"The kind of binary/process entry point (e.g. main-method, top-level, script-main, bundle-entry)."},{name:"file_path",sourceName:"FilePath",type:"string",description:"Relative path of the source file declaring the entry point."},{name:"start_line",sourceName:"StartLine",type:"integer",description:"1-based starting line number of the entry point."},{name:"command",sourceName:"Command",type:"string",description:"Shell command executed by a lifecycle or task entry point."},{name:"hook_kind",sourceName:"HookKind",type:"string",description:"Lifecycle hook classification (e.g. install, build)."},{name:"task_label",sourceName:"TaskLabel",type:"string",description:"Task label for VS Code folderOpen tasks."}],outEdges:[{rel:"TRIGGERS",toKind:"File",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"BELONGS_TO",toKind:"Project",category:"structural",description:"Links an entity to its parent project or container."},{rel:"DECLARED_IN",toKind:"File",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],inEdges:[{rel:"HAS_ENTRYPOINT",fromKind:"Project",category:"control_flow",description:"Links an executable ProjectNode to its binary or process EntryPointNode."},{rel:"IMPLEMENTS",fromKind:"Function",category:"control_flow",description:"Links a class/struct declaration to the interface it implements."},{rel:"INSTANTIATES",fromKind:"Function",category:"control_flow",description:"Links a host component to a runtime UI or subsystem component it instantiates."},{rel:"CONTAINS",fromKind:"Project",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (n:EntryPoint)-[:TRIGGERS]->(t:File)
RETURN n.name, n.entry_type, n.file_path, t.name
LIMIT 25`},{kind:"Package",pluralLabel:"Packages & Dependencies",layerId:2,layerKey:"L2_boundaries",icon:"package",order:2,idScheme:"{workspaceId}:pkg:{ecosystem}:{packageName}",purpose:"Represents an external dependency package or workspace package referenced or produced by projects.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the entity."},{name:"version",sourceName:"Version",type:"string",description:"The package version."},{name:"is_internal",sourceName:"IsInternal",type:"boolean",description:"Whether this package is produced internally by a workspace project."},{name:"ecosystem",sourceName:"Ecosystem",type:"string",description:"The package ecosystem (e.g. nuget, npm, maven, pip, go)."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"archetype",sourceName:"Archetype",type:"enum (ProjectArchetype)",description:"The architectural archetype of the package (e.g. PureUtility, ClientUi, CliTool, Framework, BackendService, DatabaseDriver, NativeAddon)."},{name:"dependency_scope",sourceName:"DependencyScope",type:"string",description:"Dependency scope (e.g. runtime, dev, test, build)."},{name:"is_external",sourceName:"IsExternal",type:"boolean",description:"Whether this package is an external third-party dependency."}],outEdges:[{rel:"IMPLEMENTED_BY",toKind:"Project",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it."},{rel:"PRODUCES",toKind:"Project",category:"type_dependency",description:"Indicates that a library project builds and produces a package."}],inEdges:[{rel:"DEPENDS_ON",fromKind:"Module",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"DEPENDS_ON",fromKind:"Project",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities."},{rel:"PRODUCES",fromKind:"Project",category:"type_dependency",description:"Indicates that a library project builds and produces a package."}],sampleCypher:`MATCH (n:Package)-[:IMPLEMENTED_BY]->(t:Project)
RETURN n.name, n.version, n.is_internal, t.name
LIMIT 25`},{kind:"File",pluralLabel:"Files",layerId:1,layerKey:"L1_physical",icon:"file-code",order:1,idScheme:"{workspaceId}:f:{relativeFilePath}",purpose:"Represents a source code file containing parsable content.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the entity."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"is_test",sourceName:"IsTest",type:"boolean",description:"Indicates whether the file is part of a test suite or test project."},{name:"project_kind",sourceName:"ProjectKind",type:"enum (ProjectEntityKind)",description:"The architectural kind of the enclosing project."},{name:"project_name",sourceName:"ProjectName",type:"string",description:"The name of the enclosing project."},{name:"line_count",sourceName:"LineCount",type:"integer",description:"Total lines of code in this file."},{name:"size_bytes",sourceName:"SizeBytes",type:"integer",description:"Size of the file in bytes."},{name:"artifact_role",sourceName:"ArtifactRole",type:"string",description:"The physical artifact role of the file (source, dist, minified, declaration, script)."},{name:"directive",sourceName:"Directive",type:"string",description:"Leading module directive pragma when present (e.g., 'use client', 'use server')."}],outEdges:[],inEdges:[{rel:"TRIGGERS",fromKind:"EntryPoint",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers."},{rel:"CONTAINS",fromKind:"Folder",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",fromKind:"Project",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"DECLARED_IN",fromKind:"Cache",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"CallArgument",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"CallLiteral",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Cloud",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"CloudResource",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Database",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"DbSchema",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Endpoint",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"EntryPoint",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"ExternalService",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Function",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Job",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Member",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Message",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Parameter",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Policy",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Query",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Scope",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Topic",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Transaction",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."},{rel:"DECLARED_IN",fromKind:"Type",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file."}],sampleCypher:`MATCH (s:EntryPoint)-[:TRIGGERS]->(n:File)
RETURN s.name, n.name, n.is_test, n.project_kind
LIMIT 25`},{kind:"Folder",pluralLabel:"Folders",layerId:1,layerKey:"L1_physical",icon:"folder",order:2,idScheme:"{workspaceId}:dir:{relativeDirectoryPath}",purpose:"Represents a directory within the indexed workspace.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the folder."},{name:"path",sourceName:"Path",type:"string",description:"The path to the folder."}],outEdges:[{rel:"CONTAINS",toKind:"File",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"Folder",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"CONTAINS",toKind:"GitSettings",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],inEdges:[{rel:"CONTAINS",fromKind:"Folder",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."},{rel:"LOCATED_IN",fromKind:"Project",category:"structural",description:"Links a project to the physical folder or files structure where it is located."}],sampleCypher:`MATCH (n:Folder)-[:CONTAINS]->(t:File)
RETURN n.name, n.path, t.name
LIMIT 25`},{kind:"GitSettings",pluralLabel:"Git Settings",layerId:1,layerKey:"L1_physical",icon:"git-commit",order:3,idScheme:"{workspaceId}:git",purpose:"Represents the Git repository configuration settings for the workspace.",properties:[{name:"name",sourceName:"Name",type:"string",description:"The name of the entity."},{name:"branch",sourceName:"Branch",type:"string",description:"The currently checked-out branch name."},{name:"origin_url",sourceName:"OriginUrl",type:"string",description:"The remote origin repository URL."},{name:"user_name",sourceName:"UserName",type:"string",description:"The git user name."},{name:"user_email",sourceName:"UserEmail",type:"string",description:"The git user email address."},{name:"path",sourceName:"Path",type:"string",description:"The path of the folder or file relative to its parent container."},{name:"commit_hash",sourceName:"CommitHash",type:"string",description:"Current Git HEAD commit hash."},{name:"head_commit",sourceName:"HeadCommit",type:"string",description:"Current Git HEAD commit hash alias."},{name:"repo_name",sourceName:"RepoName",type:"string",description:"Git repository name."}],outEdges:[],inEdges:[{rel:"USES_GIT",fromKind:"Project",category:"type_dependency",description:"Links the workspace to its repository configuration."},{rel:"CONTAINS",fromKind:"Folder",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements."}],sampleCypher:`MATCH (s:Project)-[:USES_GIT]->(n:GitSettings)
RETURN s.name, n.name, n.branch, n.origin_url
LIMIT 25`}],relationships:[{rel:"CALLED_BY",category:"control_flow",description:"Links a service, external service, or database to the function that invokes or queries it.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"ExternalService",toKind:"Function"},{fromKind:"Service",toKind:"Function"}]},{rel:"CALLS",category:"control_flow",description:"Links a calling function to the function it directly invokes.",properties:[{name:"line",type:"integer",description:"1-indexed source line of the primary invocation site."},{name:"call_count",type:"integer",description:"Aggregated number of call sites between caller and callee."},{name:"in_loop",type:"boolean",description:"True when invoked inside a for/foreach/while/do loop (N+1 risk signal)."},{name:"loop_depth",type:"integer",description:"Nesting depth of enclosing loops at the call site."},{name:"is_conditional",type:"boolean",description:"True when guarded by an if/switch/ternary branch."},{name:"in_try",type:"boolean",description:"True when enclosed inside a try/catch block."},{name:"arg_flow",type:"string",description:"Parameter-to-argument dataflow slot mapping across the call boundary."}],pairs:[{fromKind:"Endpoint",toKind:"Function"},{fromKind:"Function",toKind:"Function"},{fromKind:"Function",toKind:"Type"},{fromKind:"Procedure",toKind:"Procedure"},{fromKind:"Scope",toKind:"Function"},{fromKind:"Type",toKind:"Function"}]},{rel:"CALLS_ENDPOINT",category:"control_flow",description:"Links an external API call to the target HTTP endpoint it invokes.",properties:[{name:"evidence_kind",type:"string",description:"Provenance source (http_call, grpc_call, publish, subscribe, config)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying call-site or endpoint URNs proving this link."},{name:"hops",type:"integer",description:"Transitive call-chain hop count from workload root."}],pairs:[{fromKind:"ExternalService",toKind:"Endpoint"}]},{rel:"ENFORCED_BY",category:"control_flow",description:"Links a Layer 4 authorization Policy to the guard or middleware function enforcing it.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Policy",toKind:"Function"}]},{rel:"EXECUTES_IN_TX",category:"control_flow",description:"Links a function to an active Layer 4 database Transaction boundary under which it executes.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Transaction"}]},{rel:"EXPOSED_BY",category:"control_flow",description:"Links an entrypoint or endpoint to the type or function that exposes it.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Endpoint",toKind:"Function"},{fromKind:"Endpoint",toKind:"Type"}]},{rel:"EXPOSES",category:"control_flow",description:"Links a semantic workload (Service, App, Worker) to an endpoint or entrypoint it exposes.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Service",toKind:"Endpoint"},{fromKind:"Workload",toKind:"Job"}]},{rel:"GUARDED_BY",category:"control_flow",description:"Links an Endpoint or CQRS Message contract to a Layer 4 authorization Policy or Guard.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Endpoint",toKind:"Policy"},{fromKind:"Message",toKind:"Policy"}]},{rel:"HANDLES_COMMAND",category:"control_flow",description:"Links a command handler function to the Layer 4 CQRS Command message contract it executes.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Message"}]},{rel:"HANDLES_EVENT",category:"control_flow",description:"Links an event or notification handler function to the Layer 4 Domain or Integration Event message contract it processes.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Message"}]},{rel:"HANDLES_QUERY",category:"control_flow",description:"Links a query handler function to the Layer 4 CQRS Query message contract it executes.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Message"}]},{rel:"HAS_ENTRYPOINT",category:"control_flow",description:"Links an executable ProjectNode to its binary or process EntryPointNode.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Project",toKind:"EntryPoint"}]},{rel:"IMPLEMENTS",category:"control_flow",description:"Links a class/struct declaration to the interface it implements.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"EntryPoint"},{fromKind:"Type",toKind:"Type"}]},{rel:"INSTANTIATES",category:"control_flow",description:"Links a host component to a runtime UI or subsystem component it instantiates.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"EntryPoint"},{fromKind:"Function",toKind:"Function"},{fromKind:"Function",toKind:"Type"}]},{rel:"SERVICE_CALL",category:"control_flow",description:"Represents an HTTP, RPC, or message-based remote service invocation between services or to an external API.",properties:[{name:"evidence_kind",type:"string",description:"Provenance source (http_call, grpc_call, publish, subscribe, config)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying call-site or endpoint URNs proving this link."},{name:"hops",type:"integer",description:"Transitive call-chain hop count from workload root."}],pairs:[{fromKind:"Project",toKind:"Project"},{fromKind:"Workload",toKind:"ExternalService"},{fromKind:"Workload",toKind:"Service"},{fromKind:"Workload",toKind:"Workload"}]},{rel:"TRANSITIVELY_CALLS",category:"control_flow",description:"Links a downstream sink (query, database, external service, or cloud resource) back to functions that reach it transitively across the call graph.",properties:[{name:"hops",type:"integer",description:"Shortest call-chain hop distance from the calling function to the sink."}],pairs:[{fromKind:"ExternalService",toKind:"Function"},{fromKind:"Query",toKind:"Function"}]},{rel:"TRIGGERS",category:"control_flow",description:"Links an entry point or API endpoint to the handler function it triggers.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Endpoint",toKind:"Function"},{fromKind:"EntryPoint",toKind:"File"},{fromKind:"Job",toKind:"Function"},{fromKind:"Message",toKind:"Function"},{fromKind:"Table",toKind:"Procedure"}]},{rel:"WRAPS",category:"control_flow",description:"Links a Layer 4 Transaction boundary to the root function or handler it wraps.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Transaction",toKind:"Function"}]},{rel:"ACCESSED_BY",category:"data_flow",description:"Links a Layer 4 resource (Database, Table, Query, ExternalService) downward to the Layer 3 function or type that accesses it.",properties:[{name:"operation",type:"string",description:"Normalized data access mode (read, write, read_write, schema)."},{name:"evidence_kind",type:"string",description:"Provenance source (query, orm, table, migration, config, library_call)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying UAST/Query node URNs proving this link."},{name:"hops",type:"integer",description:"Call-chain distance when lifted transitively from helper libraries."}],pairs:[{fromKind:"Cache",toKind:"Function"},{fromKind:"ExternalService",toKind:"Function"},{fromKind:"ExternalService",toKind:"Type"},{fromKind:"Member",toKind:"Function"},{fromKind:"Procedure",toKind:"Function"},{fromKind:"Query",toKind:"Function"},{fromKind:"Query",toKind:"Type"},{fromKind:"Table",toKind:"Function"},{fromKind:"Table",toKind:"Query"},{fromKind:"Table",toKind:"Type"}]},{rel:"ATTRIBUTED_TO",category:"data_flow",description:"Links an ingress endpoint or binary entry point to a downstream database, query, cloud resource, or external service reached along its call chain.",properties:[{name:"hops",type:"integer",description:"Call-chain hop distance from the entrypoint or endpoint to the sink."},{name:"sink_kind",type:"string",description:"Target sink classification (Database, Query, ExternalService, Topic)."}],pairs:[{fromKind:"Endpoint",toKind:"Database"},{fromKind:"Endpoint",toKind:"ExternalService"},{fromKind:"Endpoint",toKind:"Query"}]},{rel:"FLOWS_TO",category:"data_flow",description:"Traces semantic dataflow between call arguments and parameters across intra- and inter-procedural hops.",properties:[{name:"line",type:"integer",description:"1-indexed source line where the value transfer occurs."},{name:"arg_index",type:"integer",description:"0-indexed target parameter or argument slot."}],pairs:[{fromKind:"CallArgument",toKind:"Parameter"},{fromKind:"Parameter",toKind:"CallArgument"}]},{rel:"HAS_PARAMETER",category:"data_flow",description:"Links a function or method to one of its semantically colored parameters.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Parameter"}]},{rel:"INVALIDATES_CACHE",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it evicts or deletes.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Cache"}]},{rel:"PASSES_ARGUMENT",category:"data_flow",description:"Links a calling function or scope to a semantically colored call argument.",properties:[{name:"line",type:"integer",description:"1-indexed source line where the value transfer occurs."},{name:"arg_index",type:"integer",description:"0-indexed target parameter or argument slot."}],pairs:[{fromKind:"Function",toKind:"CallArgument"}]},{rel:"PASSES_LITERAL",category:"data_flow",description:"Links a calling function or scope to a literal argument passed directly into an invocation.",properties:[{name:"line",type:"integer",description:"1-indexed source line where the literal argument is passed."}],pairs:[{fromKind:"Endpoint",toKind:"CallLiteral"},{fromKind:"Function",toKind:"CallLiteral"},{fromKind:"Type",toKind:"CallLiteral"}]},{rel:"PUBLISHED_BY",category:"data_flow",description:"Links a topic to the function that publishes to it.",properties:[{name:"evidence_kind",type:"string",description:"Provenance source (http_call, grpc_call, publish, subscribe, config)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying call-site or endpoint URNs proving this link."},{name:"hops",type:"integer",description:"Transitive call-chain hop count from workload root."}],pairs:[{fromKind:"Topic",toKind:"Function"}]},{rel:"PUBLISHES_TO",category:"data_flow",description:"Links a service or function to a message queue or topic it publishes messages or events to.",properties:[{name:"evidence_kind",type:"string",description:"Provenance source (http_call, grpc_call, publish, subscribe, config)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying call-site or endpoint URNs proving this link."},{name:"hops",type:"integer",description:"Transitive call-chain hop count from workload root."}],pairs:[{fromKind:"Workload",toKind:"Topic"}]},{rel:"READS_CACHE",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it reads from.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Cache"}]},{rel:"READS_FROM",category:"data_flow",description:"Links a query or workload to the table or cloud resource it reads from.",properties:[{name:"operation",type:"string",description:"Normalized data access mode (read, write, read_write, schema)."},{name:"evidence_kind",type:"string",description:"Provenance source (query, orm, table, migration, config, library_call)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying UAST/Query node URNs proving this link."},{name:"hops",type:"integer",description:"Call-chain distance when lifted transitively from helper libraries."}],pairs:[{fromKind:"Procedure",toKind:"Table"},{fromKind:"Query",toKind:"Table"},{fromKind:"Table",toKind:"Table"}]},{rel:"SUBSCRIBED_BY",category:"data_flow",description:"Links a topic to the function that subscribes to it.",properties:[{name:"evidence_kind",type:"string",description:"Provenance source (http_call, grpc_call, publish, subscribe, config)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying call-site or endpoint URNs proving this link."},{name:"hops",type:"integer",description:"Transitive call-chain hop count from workload root."}],pairs:[{fromKind:"Topic",toKind:"Function"}]},{rel:"SUBSCRIBES_TO",category:"data_flow",description:"Links a service or handler function to a message queue or topic it listens to or consumes events from.",properties:[{name:"evidence_kind",type:"string",description:"Provenance source (http_call, grpc_call, publish, subscribe, config)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying call-site or endpoint URNs proving this link."},{name:"hops",type:"integer",description:"Transitive call-chain hop count from workload root."}],pairs:[{fromKind:"Endpoint",toKind:"Topic"},{fromKind:"Worker",toKind:"Topic"}]},{rel:"TARGETED_BY",category:"data_flow",description:"Grounds a Layer 4 semantic resource (Table, Procedure, Endpoint, ExternalService, Topic, Database) downward to a Layer 3 CallArgument that targets it.",properties:[{name:"line",type:"integer",description:"1-indexed source line where the value transfer occurs."},{name:"arg_index",type:"integer",description:"0-indexed target parameter or argument slot."}],pairs:[{fromKind:"Database",toKind:"CallArgument"},{fromKind:"Endpoint",toKind:"CallArgument"},{fromKind:"ExternalService",toKind:"CallArgument"},{fromKind:"Procedure",toKind:"CallArgument"},{fromKind:"Table",toKind:"CallArgument"},{fromKind:"Topic",toKind:"CallArgument"}]},{rel:"USES_DB",category:"data_flow",description:"Links a project to a database catalog or instance it utilizes.",properties:[{name:"operation",type:"string",description:"Normalized data access mode (read, write, read_write, schema)."},{name:"evidence_kind",type:"string",description:"Provenance source (query, orm, table, migration, config, library_call)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying UAST/Query node URNs proving this link."},{name:"hops",type:"integer",description:"Call-chain distance when lifted transitively from helper libraries."}],pairs:[{fromKind:"Workload",toKind:"Database"}]},{rel:"WRITES_CACHE",category:"data_flow",description:"Links a function to a Layer 4 Cache region/key it populates or updates.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Cache"}]},{rel:"WRITES_TO",category:"data_flow",description:"Links a query or workload to the table or cloud resource it writes to.",properties:[{name:"operation",type:"string",description:"Normalized data access mode (read, write, read_write, schema)."},{name:"evidence_kind",type:"string",description:"Provenance source (query, orm, table, migration, config, library_call)."},{name:"evidence_ids",type:"string",description:"JSON array of underlying UAST/Query node URNs proving this link."},{name:"hops",type:"integer",description:"Call-chain distance when lifted transitively from helper libraries."}],pairs:[{fromKind:"Procedure",toKind:"Table"},{fromKind:"Query",toKind:"Table"}]},{rel:"DEPENDS_ON",category:"type_dependency",description:"Represents a dependency relationship between projects, packages, or other entities.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"BoundedContext",toKind:"BoundedContext"},{fromKind:"CloudResource",toKind:"CloudResource"},{fromKind:"CloudResource",toKind:"Member"},{fromKind:"Domain",toKind:"Domain"},{fromKind:"Module",toKind:"Library"},{fromKind:"Module",toKind:"Package"},{fromKind:"Project",toKind:"Package"},{fromKind:"Project",toKind:"Project"},{fromKind:"Query",toKind:"Table"}]},{rel:"DEPLOYS",category:"type_dependency",description:"Links a cloud infrastructure resource or deployment configuration to the semantic entity it provisions or deploys.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"CloudResource",toKind:"Database"},{fromKind:"CloudResource",toKind:"ExternalService"},{fromKind:"CloudResource",toKind:"Topic"},{fromKind:"CloudResource",toKind:"Workload"}]},{rel:"HOSTED_IN",category:"type_dependency",description:"Links an external service, database, messaging broker, or runtime workload to the cloud platform or vendor hosting it.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source or config line where the cloud hosting binding is declared."}],pairs:[{fromKind:"CloudResource",toKind:"Cloud"},{fromKind:"Database",toKind:"Cloud"},{fromKind:"ExternalService",toKind:"Cloud"},{fromKind:"Topic",toKind:"Cloud"},{fromKind:"Workload",toKind:"Cloud"}]},{rel:"IMPLEMENTED_BY",category:"type_dependency",description:"Links a library package to the project that implements or encapsulates it.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Database",toKind:"CloudResource"},{fromKind:"ExternalService",toKind:"CloudResource"},{fromKind:"Message",toKind:"Type"},{fromKind:"Module",toKind:"Project"},{fromKind:"Package",toKind:"Project"},{fromKind:"Policy",toKind:"Type"},{fromKind:"Table",toKind:"Type"},{fromKind:"Topic",toKind:"CloudResource"},{fromKind:"Workload",toKind:"CloudResource"}]},{rel:"INHERITS_FROM",category:"type_dependency",description:"Links a class/interface to its base class or inherited interface.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Type",toKind:"Type"}]},{rel:"OF_TYPE",category:"type_dependency",description:"Links a member variable or field to its declared type.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Member",toKind:"Type"}]},{rel:"POTENTIAL_TYPE",category:"type_dependency",description:"Links a variable or parameter to concrete classes that implement its declared interface type.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Type",toKind:"Type"}]},{rel:"PRODUCES",category:"type_dependency",description:"Indicates that a library project builds and produces a package.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Package",toKind:"Project"},{fromKind:"Project",toKind:"Package"}]},{rel:"REFERENCES",category:"type_dependency",description:"Links a child database table to a parent table via a foreign key constraint.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Table",toKind:"Table"}]},{rel:"TESTS",category:"type_dependency",description:"Links a test suite to the runtime service, application, worker, CLI tool, or shared library it verifies.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"TestSuite",toKind:"Module"}]},{rel:"USES_GIT",category:"type_dependency",description:"Links the workspace to its repository configuration.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Project",toKind:"GitSettings"}]},{rel:"USES_TYPE",category:"type_dependency",description:"Links a calling function or type reference to the type it instantiates or references.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Function",toKind:"Type"},{fromKind:"Type",toKind:"Type"}]},{rel:"BELONGS_TO",category:"structural",description:"Links an entity to its parent project or container.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"EntryPoint",toKind:"Project"}]},{rel:"CONTAINS",category:"structural",description:"Represents directory structure containment or syntactic scoping of elements.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"BoundedContext",toKind:"Database"},{fromKind:"BoundedContext",toKind:"Module"},{fromKind:"BoundedContext",toKind:"Topic"},{fromKind:"Database",toKind:"DbSchema"},{fromKind:"DbSchema",toKind:"Procedure"},{fromKind:"DbSchema",toKind:"Table"},{fromKind:"Domain",toKind:"BoundedContext"},{fromKind:"Folder",toKind:"File"},{fromKind:"Folder",toKind:"Folder"},{fromKind:"Folder",toKind:"GitSettings"},{fromKind:"Module",toKind:"Cache"},{fromKind:"Module",toKind:"Job"},{fromKind:"Module",toKind:"Message"},{fromKind:"Module",toKind:"Policy"},{fromKind:"Module",toKind:"Transaction"},{fromKind:"Procedure",toKind:"Query"},{fromKind:"Project",toKind:"EntryPoint"},{fromKind:"Project",toKind:"File"},{fromKind:"Project",toKind:"Project"},{fromKind:"Scope",toKind:"Scope"}]},{rel:"DECLARED_IN",category:"structural",description:"Links a syntactic type, function, or member declaration to its physical declaring source file.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Cache",toKind:"File"},{fromKind:"CallArgument",toKind:"File"},{fromKind:"CallLiteral",toKind:"File"},{fromKind:"Cloud",toKind:"File"},{fromKind:"CloudResource",toKind:"File"},{fromKind:"Database",toKind:"File"},{fromKind:"DbSchema",toKind:"File"},{fromKind:"Endpoint",toKind:"File"},{fromKind:"Endpoint",toKind:"Project"},{fromKind:"EntryPoint",toKind:"File"},{fromKind:"ExternalService",toKind:"File"},{fromKind:"ExternalService",toKind:"Project"},{fromKind:"Function",toKind:"File"},{fromKind:"Job",toKind:"File"},{fromKind:"Member",toKind:"File"},{fromKind:"Message",toKind:"File"},{fromKind:"Parameter",toKind:"File"},{fromKind:"Policy",toKind:"File"},{fromKind:"Query",toKind:"File"},{fromKind:"Scope",toKind:"File"},{fromKind:"Topic",toKind:"File"},{fromKind:"Transaction",toKind:"File"},{fromKind:"Type",toKind:"File"}]},{rel:"DECLARES",category:"structural",description:"Indicates that a container entity declares a sub-entity.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Endpoint",toKind:"Scope"},{fromKind:"Function",toKind:"Function"},{fromKind:"Function",toKind:"Member"},{fromKind:"Function",toKind:"Scope"},{fromKind:"Function",toKind:"Type"},{fromKind:"Type",toKind:"Type"}]},{rel:"DEFINES",category:"structural",description:"Indicates that an entity defines a particular property or configuration.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"BoundedContext",toKind:"Type"}]},{rel:"HAS_MEMBER",category:"structural",description:"Links a type declaration to its declared member variables or fields.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Type",toKind:"Member"}]},{rel:"HAS_METHOD",category:"structural",description:"Links a type declaration to its declared methods or functions.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Type",toKind:"Function"}]},{rel:"LOCATED_IN",category:"structural",description:"Links a project to the physical folder or files structure where it is located.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"Project",toKind:"Folder"}]},{rel:"OWNS",category:"structural",description:"Links a Module or BoundedContext to a database Table whose schema or write lifecycle it owns.",properties:[{name:"line",type:"integer",description:"Optional 1-indexed source line where the relationship is declared."}],pairs:[{fromKind:"BoundedContext",toKind:"Table"},{fromKind:"Module",toKind:"Table"}]}]},y="graph",m="Endpoint",L=null,B=!1,I=null,O=null,ee="",z={control_flow:!0,data_flow:!0,type_dependency:!0,structural:!0},Z={5:!0,4:!0,3:!0,2:!0,1:!0},ae={},ie=0;ie<c.nodes.length;ie++)c.nodes[ie].subtypes&&c.nodes[ie].subtypes.length>0&&(ae[c.nodes[ie].kind]=!0);var Se="";function q(o){return getComputedStyle(document.documentElement).getPropertyValue(o).trim()}for(var S={canvasBg:q("--ont-canvas-bg"),gridDot:q("--ont-grid-dot"),logical:q("--ont-c-logical"),module:q("--ont-c-module"),workload:q("--ont-c-workload"),contract:q("--ont-c-contract"),data:q("--ont-c-data"),cloud:q("--ont-c-cloud"),syntax:q("--ont-c-syntax"),slicing:q("--ont-c-slicing"),project:q("--ont-c-project"),physical:q("--ont-c-physical"),capOuterFill:q("--ont-capsule-outer-fill"),capOuterBorder:q("--ont-capsule-outer-border"),capInnerFill:q("--ont-capsule-inner-fill"),capInnerBorder:q("--ont-capsule-inner-border"),capHoverBorder:q("--ont-capsule-hover-border"),capHeadBg:q("--ont-capsule-head-bg"),capHeadHoverBg:q("--ont-capsule-head-hover-bg"),abstractRing:q("--ont-abstract-ring"),badgeBg:q("--ont-badge-bg"),badgeBorder:q("--ont-badge-border"),pillBg:q("--ont-pill-bg"),pillBorder:q("--ont-pill-border"),pillBorderActive:q("--ont-pill-border-active"),edgeIdle:q("--ont-edge-idle"),edgeDim:q("--ont-edge-dim"),edgeControl:q("--ont-edge-control"),edgeData:q("--ont-edge-data"),edgeType:q("--ont-edge-type"),edgeStruct:q("--ont-edge-struct"),nodeRing:q("--ont-node-ring"),nodeHalo:q("--ont-node-halo"),nodeHover:q("--ont-node-hover"),inkBright:q("--ont-ink-bright"),inkSoft:q("--ont-ink-soft"),inkDim:q("--ont-ink-dim"),inkZero:q("--ont-ink-zero")},ue={Domain:{fill:S.logical,glyph:"globe",cluster:8},BoundedContext:{fill:S.logical,glyph:"layers",cluster:8},Module:{fill:S.module,glyph:"package",cluster:0},Workload:{fill:S.workload,glyph:"layers",cluster:0},App:{fill:S.workload,glyph:"browser",cluster:0},Service:{fill:S.workload,glyph:"server",cluster:0},Worker:{fill:S.workload,glyph:"gear",cluster:0},CliTool:{fill:S.workload,glyph:"terminal",cluster:0},Library:{fill:S.module,glyph:"library",cluster:0},TestSuite:{fill:S.module,glyph:"beaker",cluster:0},Endpoint:{fill:S.contract,glyph:"endpoint",cluster:1},Topic:{fill:S.contract,glyph:"topic",cluster:1},Database:{fill:S.data,glyph:"database",cluster:2},DbSchema:{fill:S.data,glyph:"schema",cluster:2},Table:{fill:S.data,glyph:"table",cluster:2},Query:{fill:S.data,glyph:"query",cluster:2},Procedure:{fill:S.data,glyph:"procedure",cluster:2},ExternalService:{fill:S.cloud,glyph:"cloud",cluster:3},Cloud:{fill:S.cloud,glyph:"cloudUp",cluster:3},CloudResource:{fill:S.cloud,glyph:"server",cluster:3},Type:{fill:S.syntax,glyph:"type",cluster:4},Function:{fill:S.syntax,glyph:"function",cluster:4},Member:{fill:S.syntax,glyph:"member",cluster:4},Scope:{fill:S.syntax,glyph:"catch",cluster:4},Parameter:{fill:S.slicing,glyph:"param",cluster:5},CallArgument:{fill:S.slicing,glyph:"arg",cluster:5},CallLiteral:{fill:S.slicing,glyph:"literal",cluster:5},Project:{fill:S.project,glyph:"project",cluster:6},EntryPoint:{fill:S.project,glyph:"zap",cluster:6},Package:{fill:S.project,glyph:"package",cluster:6},File:{fill:S.physical,glyph:"file",cluster:7},Folder:{fill:S.physical,glyph:"folder",cluster:7},GitSettings:{fill:S.physical,glyph:"git",cluster:7}},Te=[{x:255,y:235,rx:145,ry:105},{x:635,y:255,rx:145,ry:85},{x:1125,y:285,rx:135,ry:110},{x:925,y:155,rx:105,ry:60},{x:705,y:495,rx:165,ry:115},{x:1065,y:575,rx:125,ry:95},{x:305,y:605,rx:130,ry:90},{x:645,y:695,rx:155,ry:55},{x:595,y:115,rx:85,ry:24}],Ae={App:{x:115,y:145},CliTool:{x:115,y:265},Workload:{x:265,y:215},Service:{x:405,y:150},Worker:{x:405,y:270},Module:{x:295,y:385},Library:{x:135,y:385},TestSuite:{x:155,y:495}},gt={App:1,Worker:1,CliTool:1,Library:1,TestSuite:1},Me={control_flow:S.edgeControl,data_flow:S.edgeData,type_dependency:S.edgeType,structural:S.edgeStruct},F={},Q=0;Q<c.nodes.length;Q++)F[c.nodes[Q].kind]=c.nodes[Q];for(var le={},ce=0;ce<c.relationships.length;ce++)le[c.relationships[ce].rel]=c.relationships[ce];function xe(o,f){var k=F[o];if(!k||!k.subtypes||k.subtypes.length===0)return[];for(var C=[],E=0;E<k.subtypes.length;E++){var p=k.subtypes[E];if(!f[p]){f[p]=!0,C.push(p);for(var P=xe(p,f),M=0;M<P.length;M++)C.push(P[M])}}return C}for(var Ee=[],Ne=0;Ne<c.nodes.length;Ne++){var Ge=c.nodes[Ne];Ge.subtypes&&Ge.subtypes.length>0&&Ee.push({kind:Ge.kind,depth:Ge.ancestors?Ge.ancestors.length:0,allDescendants:xe(Ge.kind,{})})}Ee.sort(function(o,f){return o.depth-f.depth||(o.kind<f.kind?-1:1)});function st(o){for(var f={},k=0;k<o.length;k++)f[o[k].kind]=!0;for(var C={},E={},p={},P=0;P<Ee.length;P++){var M=Ee[P];if(!ae[M.kind]&&!(!f[M.kind]||C[M.kind])){for(var W=0,K=0;K<M.allDescendants.length;K++){var $=M.allDescendants[K];f[$]&&!C[$]&&(C[$]=!0,W++),E[$]||(E[$]=M.kind)}W>0&&(p[M.kind]=W)}}for(var G=[],H=0;H<o.length;H++)C[o[H].kind]||G.push(o[H]);return{visibleDtos:G,redirectMap:E,collapsedCounts:p}}function te(o){return String(o||"").replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;").replace(/"/g,"&quot;")}function x(o,f){if(!f||o.kind.toLowerCase().indexOf(f)!==-1||o.pluralLabel.toLowerCase().indexOf(f)!==-1||o.purpose.toLowerCase().indexOf(f)!==-1||o.idScheme.toLowerCase().indexOf(f)!==-1||o.extends&&o.extends.toLowerCase().indexOf(f)!==-1)return!0;if(o.subtypes){for(var k=0;k<o.subtypes.length;k++)if(o.subtypes[k].toLowerCase().indexOf(f)!==-1)return!0}for(var C=0;C<o.properties.length;C++){var E=o.properties[C];if(E.name.toLowerCase().indexOf(f)!==-1||E.description.toLowerCase().indexOf(f)!==-1)return!0}for(var p=o.inheritedOutEdges?o.outEdges.concat(o.inheritedOutEdges):o.outEdges,P=0;P<p.length;P++){var M=p[P];if(M.rel.toLowerCase().indexOf(f)!==-1||M.toKind.toLowerCase().indexOf(f)!==-1)return!0}for(var W=o.inheritedInEdges?o.inEdges.concat(o.inheritedInEdges):o.inEdges,K=0;K<W.length;K++){var $=W[K];if($.rel.toLowerCase().indexOf(f)!==-1||$.fromKind.toLowerCase().indexOf(f)!==-1)return!0}return!1}var ke=690,Oe=440,Be=.0228,j=.001,de=.6,R=[],h={},T=[],se=1,ve=1,oe=0,Ie=0,Ce=!1,Pe=null,Xe="";try{var Pt=localStorage.getItem("ce_ontology_air");if(Pt!==null){var Gn=parseFloat(Pt);!isNaN(Gn)&&Gn>=.1&&Gn<=2.4&&(se=Gn)}var Pr=localStorage.getItem("ce_ontology_hub");if(Pr!==null){var Hn=parseFloat(Pr);!isNaN(Hn)&&Hn>=0&&Hn<=5&&(ve=Hn)}}catch{}function Mr(o){for(var f={},k=0;k<o.length;k++){var C=o[k],E=ue[C.kind]||{fill:S.physical,glyph:"file",cluster:7};f[E.cluster]||(f[E.cluster]=[]),f[E.cluster].push(C)}var p={};for(var P in f)for(var M=f[P],W=Te[P]||Te[0],K=0;K<M.length;K++){var $=M[K],G=ue[$.kind]||{fill:S.physical,glyph:"file",cluster:7},H=Number(P)===0&&M.length>1?Ae[$.kind]:null,pe=M.length===1?0:K/M.length*Math.PI*2-Math.PI/2,Fe=H?H.x:W.x+(M.length===1?0:Math.cos(pe)*W.rx),fe=H?H.y:W.y+(M.length===1?0:Math.sin(pe)*W.ry);p[$.kind]={ax:Fe,ay:fe,style:G,anchorStrength:H?.072:.048}}return p}function bs(o,f){var k=[],C={},E={};function p(qe,Qe,Je){if(qe!==Qe){var at=o[qe],lt=o[Qe];if(!(!at||!lt)){var be=qe<Qe?qe:Qe,Ve=qe<Qe?Qe:qe,wt=be+"::"+Ve;C[wt]||(C[wt]=!0,k.push({a:at,b:lt,isExt:Je}),E[qe]=(E[qe]||0)+1,E[Qe]=(E[Qe]||0)+1)}}}for(var P=0;P<c.nodes.length;P++){var M=c.nodes[P];M.extends&&p(M.kind,M.extends,!0)}for(var W=0;W<c.relationships.length;W++){var K=c.relationships[W];if(z[K.category])for(var $=0;$<K.pairs.length;$++){var G=K.pairs[$],H=f&&f[G.fromKind]||G.fromKind,pe=f&&f[G.toKind]||G.toKind;p(H,pe,!1)}}for(var Fe in o)o[Fe].degree=Math.max(1,E[Fe]||1);for(var fe=[],je=0;je<k.length;je++){var _e=k[je],De=_e.a.degree||1,He=_e.b.degree||1,me=Math.max(.22,Math.min(.78,De/(De+He))),Y=Math.max(1,Math.min(De,He)),re=_e.isExt?.54:.48/Math.sqrt(Y),Ue=Math.max(.16,Math.min(.56,re)),tt=_e.a.style.cluster===_e.b.style.cluster,nt=_e.isExt?126:tt?144:212;fe.push({source:_e.a,target:_e.b,distance:nt,strength:Ue,bias:me})}return fe}function Ja(o,f,k,C,E){for(var p=typeof E=="number"?E:1,P=Math.pow(540*C*(1+p*.25),2),M=-620*C*k,W=0;W<o.length;W++)for(var K=o[W],$=K.degree||1,G=1+p*.24*Math.max(0,$-2),H=W+1;H<o.length;H++){var pe=o[H],Fe=pe.degree||1,fe=pe.x-K.x,je=pe.y-K.y,_e=fe*fe+je*je;if(!(_e>P)){_e<1&&(fe=W%2===0?1:-1,je=H%2===0?.5:-.5,_e=1.25);var De=1+p*.24*Math.max(0,Fe-2),He=.5*(G+De)*(1+p*.08*Math.min($,Fe)),me=M*He/Math.max(_e,900);K.fx===null&&(K.vx+=fe*me,K.vy+=je*me),pe.fx===null&&(pe.vx-=fe*me,pe.vy-=je*me)}}for(var Y=0;Y<f.length;Y++){var re=f[Y],Ue=re.target.x+re.target.vx-re.source.x-re.source.vx,tt=re.target.y+re.target.vy-re.source.y-re.source.vy,nt=Math.sqrt(Ue*Ue+tt*tt)||1,qe=Math.max(0,(re.source.degree||1)+(re.target.degree||1)-4),Qe=1+p*.042*qe,Je=1/(1+p*.055*qe),at=re.distance*C*Qe,lt=(nt-at)/nt*k*re.strength*Je;Ue*=lt,tt*=lt,re.target.fx===null&&(re.target.vx-=Ue*re.bias,re.target.vy-=tt*re.bias),re.source.fx===null&&(re.source.vx+=Ue*(1-re.bias),re.source.vy+=tt*(1-re.bias))}for(var be=0;be<o.length;be++){var Ve=o[be];if(Ve.fx===null){var wt=ke+(Ve.ax-ke)*C,Mt=Oe+(Ve.ay-Oe)*C,sn=Ve.anchorStrength/(1+p*.35+p*.06*Math.max(0,(Ve.degree||1)-2));Ve.vx+=(wt-Ve.x)*sn*k,Ve.vy+=(Mt-Ve.y)*sn*k}}for(var Dt=26*Math.min(C,2.2),ft=0;ft<2;ft++)for(var mt=0;mt<o.length;mt++)for(var $e=o[mt],Ot=Dt*(1+p*.035*Math.max(0,($e.degree||1)-2)),Et=mt+1;Et<o.length;Et++){var Ze=o[Et],bn=Dt*(1+p*.035*Math.max(0,(Ze.degree||1)-2)),xt=Ot+bn,vt=Ze.x+Ze.vx-($e.x+$e.vx),Xt=Ze.y+Ze.vy-($e.y+$e.vy),qt=vt*vt+Xt*Xt;if(!(qt>=xt*xt)){qt<.01&&(vt=.5,Xt=.5,qt=.5);var Bt=Math.sqrt(qt),wn=(xt-Bt)/Bt*.42,Qt=vt*wn,zt=Xt*wn;$e.fx===null&&Ze.fx===null?($e.vx-=Qt,$e.vy-=zt,Ze.vx+=Qt,Ze.vy+=zt):$e.fx!==null&&Ze.fx===null?(Ze.vx+=Qt*2,Ze.vy+=zt*2):Ze.fx!==null&&$e.fx===null&&($e.vx-=Qt*2,$e.vy-=zt*2)}}for(var Wn=0;Wn<o.length;Wn++){var et=o[Wn];if(et.fx!==null&&et.fy!==null){et.x=et.fx,et.y=et.fy,et.vx=0,et.vy=0;continue}et.vx*=de,et.vy*=de;var Yt=Math.sqrt(et.vx*et.vx+et.vy*et.vy);Yt>28&&(et.vx=et.vx/Yt*28,et.vy=et.vy/Yt*28),et.x+=et.vx,et.y+=et.vy}}function Ea(o){Lt=[],dn={};for(var f=0;f<R.length;f++){var k=R[f],C=!1;if(k.dto.subtypes){for(var E=0;E<k.dto.subtypes.length;E++)if(h[k.dto.subtypes[E]]){C=!0;break}}var p={kind:k.dto.kind,x:k.x,y:k.y,ax:k.ax,ay:k.ay,radius:25,fill:k.style.fill,glyph:k.style.glyph,isAbstract:!!k.dto.isAbstract,extendsKind:k.dto.extends||null,collapsedCount:o&&o[k.dto.kind]?o[k.dto.kind]:0,hasExpandedSubtypes:C};Lt.push(p),dn[p.kind]=p}}var _a={};function Dr(o,f,k){_a=k||{};for(var C=R.length===0,E=h,p=Mr(o),P=[],M={},W=[],K=0;K<o.length;K++){var $=o[K];W.push($.kind);var G=p[$.kind],H=E[$.kind];if(H){H.dto=$,H.style=G.style,H.ax=G.ax,H.ay=G.ay,H.anchorStrength=G.anchorStrength,P.push(H),M[$.kind]=H;continue}var pe=ke+(G.ax-ke)*se,Fe=Oe+(G.ay-Oe)*se,fe=pe,je=Fe;if(!C&&$.extends){var _e=E[$.extends]||M[$.extends];_e&&(fe=_e.x+(pe-_e.x)*.32,je=_e.y+(Fe-_e.y)*.32)}var De={dto:$,style:G.style,x:fe,y:je,ax:G.ax,ay:G.ay,vx:0,vy:0,fx:null,fy:null,anchorStrength:G.anchorStrength};P.push(De),M[$.kind]=De}R=P,h=M,T=bs(M,f);var He=[];for(var me in z)z[me]&&He.push(me);var Y=W.join(",")+"|"+He.join(",");if(C){for(var re=1,Ue=0;Ue<220;Ue++)re+=(0-re)*Be,Ja(R,T,re,se,ve);for(var tt=0;tt<R.length;tt++)R[tt].vx=0,R[tt].vy=0;oe=0}else Y!==Xe&&!Ce&&(oe=Math.max(oe,.42));Xe=Y,Ea(_a)}function Aa(){for(var o=0;o<R.length;o++){var f=R[o];f.x=ke+(f.ax-ke)*se,f.y=Oe+(f.ay-Oe)*se,f.vx=0,f.vy=0,f.fx=null,f.fy=null}for(var k=1,C=0;C<220;C++)k+=(0-k)*Be,Ja(R,T,k,se,ve);for(var E=0;E<R.length;E++)R[E].vx=0,R[E].vy=0;oe=0,Ie=0,Ea(_a)}function aa(o,f){for(var k={},C=[],E=0;E<c.nodes.length;E++){var p=c.nodes[E];if(p.extends&&!(!o[p.kind]||!o[p.extends])){var P=p.kind+"|EXTENDS|"+p.extends,M={fromKind:p.kind,toKind:p.extends,rel:"EXTENDS",category:"type_dependency",isExtends:!0,priority:1};k[P]=M,C.push(M)}}for(var W=0;W<c.relationships.length;W++){var K=c.relationships[W];if(z[K.category])for(var $=0;$<K.pairs.length;$++){var G=K.pairs[$],H=f&&f[G.fromKind]||G.fromKind,pe=f&&f[G.toKind]||G.toKind;if(!(!o[H]||!o[pe])&&!(H===pe&&G.fromKind!==G.toKind)){var Fe=1;K.rel==="DECLARED_IN"||K.rel==="BELONGS_TO"?Fe=4:gt[H]||gt[pe]?Fe=3:(H==="Service"||pe==="Service"||H==="Workload"||pe==="Workload"||K.category==="structural")&&(Fe=2);var fe=H+"|"+K.rel+"|"+pe;if(k[fe])Fe<k[fe].priority&&(k[fe].priority=Fe);else{var je={fromKind:H,toKind:pe,rel:K.rel,category:K.category,priority:Fe};k[fe]=je,C.push(je)}}}}for(var _e={},De={},He=[],me=0;me<C.length;me++){var Y=C[me];if(Y.fromKind===Y.toKind){var re=_e[Y.fromKind]||0;_e[Y.fromKind]=re+1,He.push({fromKind:Y.fromKind,toKind:Y.toKind,rel:Y.rel,category:Y.category,isSelf:!0,slot:re,offset:0,priority:Y.priority})}else{var Ue=Y.fromKind<Y.toKind?Y.fromKind:Y.toKind,tt=Y.fromKind<Y.toKind?Y.toKind:Y.fromKind,nt=Ue+"::"+tt;De[nt]||(De[nt]=[]),De[nt].push(Y)}}for(var qe in De)for(var Qe=De[qe],Je=0;Je<Qe.length;Je++){var at=Qe[Je],lt=22;Qe.length>1&&(lt=(Je-(Qe.length-1)/2)*34,Math.abs(lt)<6&&(lt=14)),He.push({fromKind:at.fromKind,toKind:at.toKind,rel:at.rel,category:at.category,isExtends:!!at.isExtends,isSelf:!1,slot:0,offset:lt,priority:at.priority})}return He.sort(function(be,Ve){return be.priority-Ve.priority}),He}var Lt=[],dn={},vn=[],ye={panX:0,panY:0,zoom:.72},Za=!1,rn=!0,Ia=0,Or=0,Ye=null;function Wt(o,f,k,C,E,p){var P=Math.min(p,C/2,E/2);o.beginPath(),o.moveTo(f+P,k),o.arcTo(f+C,k,f+C,k+E,P),o.arcTo(f+C,k+E,f,k+E,P),o.arcTo(f,k+E,f,k,P),o.arcTo(f,k,f+C,k,P),o.closePath()}function bo(o,f,k,C){o.save(),o.translate(k,C),o.strokeStyle=S.inkBright,o.fillStyle=S.inkBright,o.lineWidth=1.65,o.lineCap="round",o.lineJoin="round",f==="globe"?(o.beginPath(),o.arc(0,0,6.8,0,Math.PI*2),o.stroke(),o.beginPath(),o.ellipse(0,0,3.1,6.8,0,0,Math.PI*2),o.stroke(),o.beginPath(),o.moveTo(-6.6,0),o.lineTo(6.6,0),o.stroke()):f==="database"||f==="procedure"?(o.beginPath(),o.ellipse(0,-5,6.5,2.6,0,0,Math.PI*2),o.stroke(),o.beginPath(),o.moveTo(-6.5,-5),o.lineTo(-6.5,5),o.arc(0,5,6.5,Math.PI,0,!0),o.lineTo(6.5,-5),o.stroke()):f==="schema"?(Wt(o,-6.5,-6,13,4.5,1.5),o.stroke(),Wt(o,-6.5,1.5,5.2,4.5,1.2),o.stroke(),Wt(o,1.3,1.5,5.2,4.5,1.2),o.stroke(),o.beginPath(),o.moveTo(0,-1.5),o.lineTo(0,0),o.moveTo(-3.9,0),o.lineTo(3.9,0),o.moveTo(-3.9,0),o.lineTo(-3.9,1.5),o.moveTo(3.9,0),o.lineTo(3.9,1.5),o.stroke()):f==="layers"?(o.beginPath(),o.moveTo(0,-6.5),o.lineTo(7,-3),o.lineTo(0,.5),o.lineTo(-7,-3),o.closePath(),o.stroke(),o.beginPath(),o.moveTo(-7,.8),o.lineTo(0,4.2),o.lineTo(7,.8),o.moveTo(-7,4.2),o.lineTo(0,7.2),o.lineTo(7,4.2),o.stroke()):f==="table"?(Wt(o,-7,-6,14,12,2),o.stroke(),o.beginPath(),o.moveTo(-7,-1.5),o.lineTo(7,-1.5),o.moveTo(-1.5,-1.5),o.lineTo(-1.5,6),o.stroke()):f==="query"?(o.beginPath(),o.arc(-1.5,-1.5,5,0,Math.PI*2),o.moveTo(2.2,2.2),o.lineTo(6.8,6.8),o.stroke()):f==="endpoint"?(o.beginPath(),o.arc(0,0,2.2,0,Math.PI*2),o.fill(),o.beginPath(),o.arc(0,0,5.5,-Math.PI*.7,Math.PI*.7),o.stroke(),o.beginPath(),o.arc(0,0,5.5,Math.PI*.3,Math.PI*1.7),o.stroke()):f==="topic"?(Wt(o,-7,-5,14,10,2),o.stroke(),o.beginPath(),o.moveTo(-6.5,-4.2),o.lineTo(0,1),o.lineTo(6.5,-4.2),o.stroke()):f==="cloud"||f==="cloudUp"?(o.beginPath(),o.arc(-2.5,1,3.8,Math.PI*.5,Math.PI*1.5),o.arc(1,-1.5,4.2,Math.PI,Math.PI*1.95),o.arc(4.2,1.5,3.2,Math.PI*1.5,Math.PI*.5),o.closePath(),o.stroke()):f==="function"?(o.beginPath(),o.moveTo(2.5,-6.5),o.quadraticCurveTo(-1,-6.5,-1,-2),o.lineTo(-1,6.5),o.moveTo(-4.5,-1),o.lineTo(3,-1),o.stroke()):f==="type"?(o.beginPath(),o.moveTo(0,-7),o.lineTo(6.5,-3.5),o.lineTo(6.5,3.5),o.lineTo(0,7),o.lineTo(-6.5,3.5),o.lineTo(-6.5,-3.5),o.closePath(),o.stroke()):f==="param"||f==="arg"||f==="literal"?(o.beginPath(),o.moveTo(-4,-5.5),o.lineTo(-7,0),o.lineTo(-4,5.5),o.moveTo(4,-5.5),o.lineTo(7,0),o.lineTo(4,5.5),f!=="param"&&(o.moveTo(-1.5,0),o.lineTo(1.5,0)),o.stroke()):f==="folder"?(o.beginPath(),o.moveTo(-7,-5),o.lineTo(-2,-5),o.lineTo(0,-3),o.lineTo(7,-3),o.lineTo(7,5.5),o.lineTo(-7,5.5),o.closePath(),o.stroke()):f==="file"?(o.beginPath(),o.moveTo(-5,-6.5),o.lineTo(2,-6.5),o.lineTo(5.5,-3),o.lineTo(5.5,6.5),o.lineTo(-5,6.5),o.closePath(),o.stroke()):f==="package"||f==="project"?(Wt(o,-6.5,-5.5,13,11,2),o.stroke(),o.beginPath(),o.moveTo(-6.5,-1.5),o.lineTo(6.5,-1.5),o.stroke()):f==="zap"?(o.beginPath(),o.moveTo(1,-7),o.lineTo(-5,.5),o.lineTo(0,.5),o.lineTo(-1,7),o.lineTo(5,-.5),o.lineTo(0,-.5),o.closePath(),o.stroke()):(Wt(o,-6.5,-5.5,13,11,2.5),o.stroke(),o.beginPath(),o.moveTo(-3.5,0),o.lineTo(3.5,0),o.stroke()),o.restore()}function Br(o,f,k,C,E,p){o.save(),o.translate(f,k),o.rotate(C),o.fillStyle=E,o.beginPath(),o.moveTo(0,0),o.lineTo(-p,-p*.54),o.lineTo(-p*.78,0),o.lineTo(-p,p*.54),o.closePath(),o.fill(),o.restore()}function ws(o,f,k,C,E,p){o.save(),o.translate(f,k),o.rotate(C),o.fillStyle=S.canvasBg,o.strokeStyle=E,o.lineWidth=1.5,o.lineJoin="round",o.beginPath(),o.moveTo(0,0),o.lineTo(-p,-p*.58),o.lineTo(-p,p*.58),o.closePath(),o.fill(),o.stroke(),o.restore()}function xn(){var o=document.getElementById("ont-canvas-frame");if(!(!o||Lt.length===0)){var f=o.clientWidth||760,k=o.clientHeight||640,C=document.getElementById("ont-filter-overlay"),E=0;C&&getComputedStyle(C).position==="absolute"&&(E=(C.offsetHeight||30)+14);for(var p=Math.max(160,k-E),P=1e9,M=1e9,W=-1e9,K=-1e9,$=0;$<Lt.length;$++){var G=Lt[$],H=G.x,pe=G.y;if(oe>.05&&typeof G.ax=="number"){var Fe=ke+(G.ax-ke)*se,fe=Oe+(G.ay-Oe)*se;Fe-68<P&&(P=Fe-68),fe-74<M&&(M=fe-74),Fe+68>W&&(W=Fe+68),fe+88>K&&(K=fe+88)}H-68<P&&(P=H-68),pe-74<M&&(M=pe-74),H+68>W&&(W=H+68),pe+108>K&&(K=pe+108)}var je=Math.max(200,W-P),_e=Math.max(200,K-M),De=Math.max(.22,Math.min(1.85,Math.min((f-40)/je,(p-36)/_e)));ye.zoom=De,ye.panX=f/2-(P+W)/2*De,ye.panY=E+p/2-(M+K)/2*De}}function er(o,f){for(var k=(o-ye.panX)/ye.zoom,C=(f-ye.panY)/ye.zoom,E=Lt.length-1;E>=0;E--){var p=Lt[E],P=!!(p.collapsedCount&&p.collapsedCount>0||p.hasExpandedSubtypes);if(P){var M=p.x-p.radius*.78-14,W=p.y-p.radius*.74-9;if(k>=M-4&&k<=M+34&&C>=W-4&&C<=W+22)return p.kind}}return null}function tr(o,f){for(var k=(o-ye.panX)/ye.zoom,C=(f-ye.panY)/ye.zoom,E=Lt.length-1;E>=0;E--){var p=Lt[E],P=k-p.x,M=C-p.y;if(P*P+M*M<=1024)return p}return null}function Tt(){if(y==="graph"){var o=document.getElementById("ont-graph-canvas"),f=document.getElementById("ont-canvas-frame");if(!(!o||!f)){var k=f.clientWidth||760,C=f.clientHeight||640;!Za&&k>80&&Lt.length>0&&(Za=!0,xn());var E=window.devicePixelRatio||1;o.width=Math.max(1,Math.floor(k*E)),o.height=Math.max(1,Math.floor(C*E));var p=o.getContext("2d");if(p){p.setTransform(E,0,0,E,0,0),p.fillStyle=S.canvasBg,p.fillRect(0,0,k,C),p.fillStyle=S.gridDot;for(var P=32,M=(ye.panX%P+P)%P,W=(ye.panY%P+P)%P,K=M;K<k;K+=P)for(var $=W;$<C;$+=P)p.fillRect(K,$,1.4,1.4);var G=L,H={};if(G){H[G]=!0;for(var pe=dn[G],Fe={};pe&&pe.extendsKind&&!Fe[pe.extendsKind];)Fe[pe.extendsKind]=!0,H[pe.extendsKind]=!0,pe=dn[pe.extendsKind]}var fe={};for(var je in H)fe[je]=!0;if(G)for(var _e=0;_e<vn.length;_e++)H[vn[_e].fromKind]&&(fe[vn[_e].toKind]=!0),H[vn[_e].toKind]&&(fe[vn[_e].fromKind]=!0);p.save(),p.translate(ye.panX,ye.panY),p.scale(ye.zoom,ye.zoom);for(var De=[],He=0;He<vn.length;He++){var me=vn[He],Y=dn[me.fromKind],re=dn[me.toKind];if(!(!Y||!re)){var Ue=!!(G&&(H[me.fromKind]||H[me.toKind])),tt=!!(G&&!Ue),nt=tt?S.edgeDim:me.isExtends?Ue?S.capHoverBorder:S.abstractRing:Ue?Me[me.category]||S.edgeControl:S.edgeIdle;if(p.strokeStyle=nt,p.lineWidth=Ue?1.9:me.isExtends?1.5:1.25,me.isSelf){var qe=-Math.PI*.64-me.slot*.55,Qe=qe-.42,Je=qe+.42,at=Y.radius,lt=Y.x+Math.cos(Qe)*at,be=Y.y+Math.sin(Qe)*at,Ve=Y.x+Math.cos(Je)*(at+3),wt=Y.y+Math.sin(Je)*(at+3),Mt=at+42+me.slot*16,sn=Y.x+Math.cos(Qe-.18)*Mt,Dt=Y.y+Math.sin(Qe-.18)*Mt,ft=Y.x+Math.cos(Je+.18)*Mt,mt=Y.y+Math.sin(Je+.18)*Mt;p.beginPath(),p.moveTo(lt,be),p.bezierCurveTo(sn,Dt,ft,mt,Ve,wt),p.stroke(),tt||(Br(p,Ve,wt,Math.atan2(wt-mt,Ve-ft),nt,7),De.push({mx:.125*lt+.375*sn+.375*ft+.125*Ve,my:.125*be+.375*Dt+.375*mt+.125*wt,text:me.rel,active:Ue,prio:Ue?0:me.priority}));continue}var $e=me.fromKind<me.toKind,Ot=$e?Y.x:re.x,Et=$e?Y.y:re.y,Ze=$e?re.x:Y.x,bn=$e?re.y:Y.y,xt=Ze-Ot,vt=bn-Et,Xt=Math.sqrt(xt*xt+vt*vt)||1,qt=(Y.x+re.x)/2+-vt/Xt*me.offset,Bt=(Y.y+re.y)/2+xt/Xt*me.offset,wn=qt-Y.x,Qt=Bt-Y.y,zt=Math.sqrt(wn*wn+Qt*Qt)||1,Wn=Y.x+wn/zt*Y.radius,et=Y.y+Qt/zt*Y.radius,Yt=re.x-qt,Sn=re.y-Bt,Un=Math.sqrt(Yt*Yt+Sn*Sn)||1,qn=re.x-Yt/Un*(re.radius+(me.isExtends?4:3)),sr=re.y-Sn/Un*(re.radius+(me.isExtends?4:3));p.save(),me.isExtends&&p.setLineDash([5,4]),p.beginPath(),p.moveTo(Wn,et),p.quadraticCurveTo(qt,Bt,qn,sr),p.stroke(),p.restore(),tt||(me.isExtends?ws(p,qn,sr,Math.atan2(Sn,Yt),nt,Ue?9.5:8.4):Br(p,qn,sr,Math.atan2(Sn,Yt),nt,Ue?7.8:6.6),De.push({mx:.25*Wn+.5*qt+.25*qn,my:.25*et+.5*Bt+.25*sr,text:me.rel,active:Ue,isExtends:me.isExtends,prio:Ue?0:me.priority}))}}for(var or=[],Da=0;Da<Lt.length;Da++){var Le=Lt[Da],la=Le.kind===L,Ts=Le.kind===I,kn=!!(G&&!fe[Le.kind]),ir=Le.x*ye.zoom+ye.panX,Oa=Le.y*ye.zoom+ye.panY,Ba=(Le.radius+14)*ye.zoom;if(or.push({minX:ir-Ba,minY:Oa-Ba,maxX:ir+Ba,maxY:Oa+Ba+18*ye.zoom}),p.save(),kn&&(p.globalAlpha=.34),(la||Ts)&&(p.beginPath(),p.arc(Le.x,Le.y,Le.radius+6.5,0,Math.PI*2),p.fillStyle=la?S.nodeHalo:S.nodeHover,p.fill()),Le.isAbstract&&(p.save(),p.beginPath(),p.arc(Le.x,Le.y,Le.radius+4,0,Math.PI*2),p.setLineDash([3.5,3]),p.lineWidth=1.3,p.strokeStyle=S.abstractRing,p.stroke(),p.restore()),p.beginPath(),p.arc(Le.x,Le.y,Le.radius,0,Math.PI*2),p.fillStyle=Le.fill,p.fill(),p.lineWidth=la?2.4:1.7,p.strokeStyle=la?S.edgeControl:S.nodeRing,p.stroke(),bo(p,Le.glyph,Le.x,Le.y),Le.collapsedCount&&Le.collapsedCount>0||Le.hasExpandedSubtypes){var Fa=Le.collapsedCount&&Le.collapsedCount>0?"+"+Le.collapsedCount:"−";p.font='400 10px "Atkinson Hyperlegible Mono", ui-monospace, monospace';var ca=Math.max(22,p.measureText(Fa).width+10),lr=17,Ft=Le.x-Le.radius*.78-ca/2,Qn=Le.y-Le.radius*.74-lr/2,cr=O===Le.kind;Wt(p,Ft,Qn,ca,lr,8.5),p.fillStyle=cr?S.capHeadHoverBg:S.capHeadBg,p.fill(),p.lineWidth=1.2,p.strokeStyle=cr?S.capHoverBorder:S.capInnerBorder,p.stroke(),p.fillStyle=S.inkBright,p.textAlign="center",p.textBaseline="middle",p.fillText(Fa,Ft+ca/2,Qn+lr/2+.5)}p.font='400 12px "Host Grotesk", system-ui, sans-serif',p.fillStyle=kn?S.inkDim:S.inkBright,p.textAlign="center",p.textBaseline="top",p.fillText(Le.kind,Le.x,Le.y+Le.radius+7),p.restore()}if(p.restore(),ye.zoom>=.42){De.sort(function(Ur,wo){return Ur.prio-wo.prio}),p.font='400 9.5px "Atkinson Hyperlegible Mono", ui-monospace, monospace',p.textAlign="center",p.textBaseline="middle";for(var zn=0;zn<De.length;zn++){var Tn=De[zn],Mn=Tn.mx*ye.zoom+ye.panX,Dn=Tn.my*ye.zoom+ye.panY;if(!(Mn<-40||Mn>k+40||Dn<-20||Dn>C+20)){var On=p.measureText(Tn.text).width+11,Yn=16,da={minX:Mn-On/2-3,minY:Dn-Yn/2-2,maxX:Mn+On/2+3,maxY:Dn+Yn/2+2},Cs=!1;if(!Tn.active)for(var Wr=0;Wr<or.length;Wr++){var dr=or[Wr];if(!(da.maxX<dr.minX||da.minX>dr.maxX||da.maxY<dr.minY||da.minY>dr.maxY)){Cs=!0;break}}Cs||(or.push(da),Wt(p,Mn-On/2,Dn-Yn/2,On,Yn,5),p.fillStyle=S.pillBg,p.fill(),p.lineWidth=1,p.strokeStyle=Tn.active?S.pillBorderActive:Tn.isExtends?S.capInnerBorder:S.pillBorder,p.stroke(),p.fillStyle=Tn.active?S.inkBright:Tn.isExtends?S.capHoverBorder:S.inkSoft,p.fillText(Tn.text,Mn,Dn+.5))}}}}}}}function Fr(o){var f={},k=[],C={},E=F[o];if(!E)return{badges:f,conns:k};for(var p=E.inheritedOutEdges?E.outEdges.concat(E.inheritedOutEdges):E.outEdges,P=0;P<p.length;P++){var M=p[P];if(z[M.category]){var W="out|"+M.rel+"|"+M.toKind;C[W]||(C[W]=!0,f[M.toKind]||(f[M.toKind]=[]),f[M.toKind].push({dir:"out",rel:M.rel,cat:M.category}),k.push({peer:M.toKind,rel:M.rel,dir:"out",cat:M.category}))}}for(var K=E.inheritedInEdges?E.inEdges.concat(E.inheritedInEdges):E.inEdges,$=0;$<K.length;$++){var G=K[$];if(z[G.category]){var H="in|"+G.rel+"|"+G.fromKind;C[H]||(C[H]=!0,f[G.fromKind]||(f[G.fromKind]=[]),f[G.fromKind].push({dir:"in",rel:G.rel,cat:G.category}),k.push({peer:G.fromKind,rel:G.rel,dir:"in",cat:G.category}))}}return{badges:f,conns:k}}function jr(o,f){if(o){var k=document.getElementById("insp-layer-pill");k.textContent="Layer "+o.layerId,k.className="ont-layer-pill ont-layer-pill--l"+o.layerId;var C=document.getElementById("insp-abstract-pill");C&&(C.hidden=!o.isAbstract);var E=document.getElementById("insp-lineage");if(E){var p="";if(o.ancestors&&o.ancestors.length>0){p+='<div class="ont-lineage-row"><span class="ont-layer-sub">Extends</span>';for(var P=0;P<o.ancestors.length;P++){var M=o.ancestors[P];p+='<button type="button" class="ont-jump-btn" data-select-kind="'+te(M)+'">:'+te(M)+"</button>"}p+="</div>"}if(o.subtypes&&o.subtypes.length>0){p+='<div class="ont-lineage-row"><span class="ont-layer-sub">Subtypes ('+o.subtypes.length+")</span>";for(var W=0;W<o.subtypes.length;W++){var K=o.subtypes[W];p+='<button type="button" class="ont-jump-btn" data-select-kind="'+te(K)+'">:'+te(K)+"</button>"}p+="</div>"}E.innerHTML=p,E.hidden=!p}document.getElementById("insp-plural").textContent=o.pluralLabel,document.getElementById("insp-title").textContent=":"+o.kind,document.getElementById("insp-purpose").textContent=o.purpose,document.getElementById("insp-urn").textContent=o.idScheme||"n/a",document.getElementById("insp-props-heading").textContent="Collected properties ("+o.properties.length+" + "+c.commonProperties.length+" base)";for(var $="",G=0;G<o.properties.length;G++){var H=o.properties[G],pe=f&&(H.name.toLowerCase().indexOf(f)!==-1||H.description.toLowerCase().indexOf(f)!==-1),Fe=H.inheritedFrom?'<code class="ont-edge-prop">via :'+te(H.inheritedFrom)+"</code>":"";$+='<div class="ont-prop-item'+(pe?" is-match":"")+'"><div class="ont-prop-top"><code class="ont-prop-name">'+te(H.name)+'</code><span class="ont-prop-right">'+Fe+'<code class="ont-prop-type">'+te(H.type)+'</code></span></div><span class="ont-prop-desc">'+te(H.description)+"</span></div>"}document.getElementById("insp-props-list").innerHTML=$;var fe=o.inheritedOutEdges?o.outEdges.concat(o.inheritedOutEdges):o.outEdges,je=o.inheritedInEdges?o.inEdges.concat(o.inheritedInEdges):o.inEdges;document.getElementById("insp-rels-heading").textContent="Typed relationships ("+fe.length+" out, "+je.length+" in)";for(var _e="",De=0;De<fe.length;De++){var He=fe[De],me=le[He.rel],Y="";if(me&&me.properties&&me.properties.length>1){Y='<div class="ont-edge-props-row">';for(var re=0;re<me.properties.length;re++){var Ue=me.properties[re];Y+='<code class="ont-edge-prop" title="'+te(Ue.description)+'">r.'+te(Ue.name)+"</code>"}Y+="</div>"}var tt=He.inheritedFrom?'<code class="ont-edge-prop">via :'+te(He.inheritedFrom)+"</code>":"";_e+='<div class="ont-rel-row"><div class="ont-rel-line"><code class="ont-edge-tag ont-edge-tag--'+te(He.category)+'">-[:'+te(He.rel)+']-&gt;</code><button type="button" class="ont-jump-btn" data-select-kind="'+te(He.toKind)+'">:'+te(He.toKind)+"</button>"+tt+'</div><span class="ont-prop-desc">'+te(He.description)+"</span>"+Y+"</div>"}for(var nt=0;nt<je.length;nt++){var qe=je[nt],Qe=qe.inheritedFrom?'<code class="ont-edge-prop">via :'+te(qe.inheritedFrom)+"</code>":"";_e+='<div class="ont-rel-row"><div class="ont-rel-line"><button type="button" class="ont-jump-btn" data-select-kind="'+te(qe.fromKind)+'">:'+te(qe.fromKind)+'</button><code class="ont-edge-tag ont-edge-tag--'+te(qe.category)+'">-[:'+te(qe.rel)+"]-&gt;</code>"+Qe+'</div><span class="ont-prop-desc">'+te(qe.description)+"</span></div>"}document.getElementById("insp-rels-list").innerHTML=_e,document.getElementById("insp-cypher").textContent=o.sampleCypher;var Je=document.getElementById("insp-compact-props-label");Je&&(Je.textContent="Properties ("+o.properties.length+" + "+c.commonProperties.length+" base)");var at=document.getElementById("insp-compact-props");if(at){for(var lt="",be=Math.min(6,o.properties.length),Ve=0;Ve<be;Ve++){var wt=o.properties[Ve];lt+='<code class="ont-edge-prop" title="'+te(wt.description)+'">'+te(wt.name)+": "+te(wt.type)+"</code>"}o.properties.length>6&&(lt+='<code class="ont-edge-prop">+'+(o.properties.length-6)+" more</code>"),at.innerHTML=lt}var Mt=document.getElementById("insp-compact-rels-label");Mt&&(Mt.textContent="Connected entities ("+fe.length+" out, "+je.length+" in)");var sn=document.getElementById("insp-compact-rels");if(sn){for(var Dt={},ft=[],mt=0;mt<fe.length;mt++){var $e=fe[mt].toKind;Dt[$e]||(Dt[$e]=!0,ft.push($e))}for(var Ot=0;Ot<je.length;Ot++){var Et=je[Ot].fromKind;Dt[Et]||(Dt[Et]=!0,ft.push(Et))}for(var Ze="",bn=Math.min(6,ft.length),xt=0;xt<bn;xt++){var vt=ft[xt];Ze+='<button type="button" class="ont-jump-btn" data-select-kind="'+te(vt)+'">:'+te(vt)+"</button>"}ft.length>6&&(Ze+='<code class="ont-edge-prop">+'+(ft.length-6)+" more</code>"),sn.innerHTML=Ze}var Xt=document.getElementById("entity-inspector"),qt=document.getElementById("ont-graph-panel"),Bt=!!(qt&&qt.classList.contains("is-fullscreen"));if(Xt){Xt.hidden=y==="graph"&&!L;var wn=y==="layers"||Bt||B;Xt.classList.toggle("is-compact",!wn),Xt.classList.toggle("is-expanded-view",wn)}var Qt=document.getElementById("insp-toggle-mode-btn");Qt&&(Qt.hidden=y==="layers"||Bt,Qt.textContent=B?"Compact":"Full");var zt=document.getElementById("insp-close-btn");zt&&(zt.hidden=y==="layers")}}function ra(o){var f=document.getElementById("ont-focus-label"),k=document.getElementById("ont-focus-count"),C=document.getElementById("ont-focus-links");if(!(!f||!k||!C)){if(f.textContent="Active connections for :"+m,k.textContent=o.length+" active links",o.length===0){C.innerHTML='<span class="ont-layer-sub">Enable relationship category filters above to display connected entities.</span>';return}for(var E=Math.min(12,o.length),p="",P=0;P<E;P++){var M=o[P],W=M.dir==="out"?"out: "+te(M.rel)+" :"+te(M.peer):"in: :"+te(M.peer)+" "+te(M.rel);p+='<button type="button" class="ont-focus-chip ont-focus-chip--'+te(M.cat)+'" data-select-kind="'+te(M.peer)+'"><code>'+W+"</code></button>"}C.innerHTML=p}}function Nn(o,f){return!!Z[o.layerId]&&x(o,f)}function Rn(){if(Pe!==null||Ce)return;function o(){if(Pe=null,!(Ce||y!=="graph")){if(oe+=(Ie-oe)*Be,oe<j&&Ie===0){oe=0;return}Ja(R,T,oe,se,ve),Ea(_a),Tt(),Pe=requestAnimationFrame(o)}}Pe=requestAnimationFrame(o)}function Ss(o){for(var f=[],k=0;k<c.nodes.length;k++){var C=c.nodes[k];Nn(C,o)&&f.push(C)}for(var E=st(f),p=E.visibleDtos,P={},M=[],W=0;W<p.length;W++)P[p[W].kind]=!0,M.push(p[W].kind);for(var K=[],$=0;$<Ee.length;$++){var G=Ee[$].kind;K.push(G+":"+(ae[G]?"1":"0"))}var H=M.join(",")+"|"+K.join(","),pe=!!(Se&&Se!==H);Se=H,L&&!P[L]&&(L=E.redirectMap[L]||null),Dr(p,E.redirectMap,E.collapsedCounts),vn=aa(P,E.redirectMap),pe&&Za&&Lt.length>0&&(rn=!0,xn()),!Ce&&(oe>=j||Ie>0)&&Rn()}function Ct(){var o=ee.trim().toLowerCase(),f=F[m];if(!f||!Z[f.layerId]){for(var k=0;k<c.nodes.length;k++)if(Nn(c.nodes[k],o)){m=c.nodes[k].kind;break}if(!F[m]||!Z[F[m].layerId]){for(var C=0;C<c.nodes.length;C++)if(Z[c.nodes[C].layerId]){m=c.nodes[C].kind;break}}}for(var E=Fr(m),p=document.querySelectorAll(".ont-node-btn"),P=["control_flow","data_flow","type_dependency","structural"],M=0;M<p.length;M++){var W=p[M],K=W.getAttribute("data-kind"),$=F[K];if($){var G=Nn($,o);W.hidden=!G;var H=K===m,pe=E.badges[K]||[],Fe=pe.length>0,fe=Fe?pe[0].cat:"";W.setAttribute("aria-selected",H?"true":"false"),W.classList.toggle("is-neighbor",!H&&Fe),W.classList.toggle("is-dimmed",!H&&!Fe);for(var je=0;je<P.length;je++)W.classList.toggle("is-neighbor--"+P[je],!H&&Fe&&fe===P[je])}}for(var _e=document.querySelectorAll(".ont-layer[data-layer-id]"),De=0;De<_e.length;De++){var He=Number(_e[De].getAttribute("data-layer-id"));_e[De].hidden=!Z[He]}for(var me=document.querySelectorAll(".ont-layer-btn"),Y=0;Y<me.length;Y++){var re=Number(me[Y].getAttribute("data-layer"));me[Y].setAttribute("aria-pressed",Z[re]?"true":"false")}var Ue=document.getElementById("ont-capsule-group");Ue&&(Ue.hidden=y!=="graph"||!Z[4]);for(var tt=document.querySelectorAll(".ont-capsule-btn"),nt=0;nt<tt.length;nt++){var qe=tt[nt].getAttribute("data-hierarchy"),Qe=!!ae[qe],Je=F[qe];if(Je&&Je.ancestors)for(var at=0;at<Je.ancestors.length;at++)ae[Je.ancestors[at]]||(Qe=!1);tt[nt].setAttribute("aria-pressed",Qe?"true":"false")}var lt=document.getElementById("ont-graph-panel"),be=document.getElementById("ont-canvas-frame"),Ve=document.getElementById("ont-graph-foot"),wt=document.getElementById("ont-graph-zoom-group"),Mt=document.getElementById("ont-swimlanes"),sn=be?be.hidden:!1;lt&&lt.classList.toggle("is-layers-mode",y==="layers"),be&&(be.hidden=y!=="graph"),Ve&&(Ve.hidden=y!=="graph"),wt&&(wt.hidden=y!=="graph"),Mt&&(Mt.hidden=y!=="layers");var Dt=document.getElementById("graph-show-all");Dt&&(Dt.hidden=!L);for(var ft=document.querySelectorAll(".ont-mode-btn"),mt=0;mt<ft.length;mt++){var $e=ft[mt].getAttribute("data-mode");ft[mt].setAttribute("aria-pressed",$e===y?"true":"false")}Ss(o),sn&&y==="graph"&&(rn=!0,xn()),Tt(),ra(E.conns),jr(F[m],o)}function Kr(o){if(o){var f=!ae[o],k=F[o];if(k&&k.ancestors)for(var C=0;C<k.ancestors.length;C++)ae[k.ancestors[C]]||(f=!0,ae[k.ancestors[C]]=!0);ae[o]=f,rn=!0,Ct(),xn(),Tt()}}document.addEventListener("click",function(o){var f=o.target.closest("#insp-close-btn");if(f){L=null,B=!1,Ct();return}var k=o.target.closest("#insp-toggle-mode-btn");if(k){B=!B,Ct();return}var C=o.target.closest(".ont-mode-btn");if(C){y=C.getAttribute("data-mode")||"graph",Ct();return}var E=o.target.closest(".ont-capsule-btn");if(E){Kr(E.getAttribute("data-hierarchy"));return}var p=o.target.closest(".ont-layer-btn");if(p){var P=Number(p.getAttribute("data-layer"));Z[P]=!Z[P],!Z[5]&&!Z[4]&&!Z[3]&&!Z[2]&&!Z[1]&&(Z={5:!0,4:!0,3:!0,2:!0,1:!0}),Ct();return}var M=o.target.closest(".ont-node-btn");if(M){m=M.getAttribute("data-kind"),Ct();return}var W=o.target.closest("[data-select-kind]");if(W){m=W.getAttribute("data-select-kind");var K=F[m];if(K&&(Z[K.layerId]=!0,K.ancestors))for(var $=0;$<K.ancestors.length;$++)ae[K.ancestors[$]]=!0;y==="graph"&&(L=m),Ct();return}var G=o.target.closest(".ont-cat-btn");if(G){var H=G.getAttribute("data-cat");z[H]=!z[H],G.setAttribute("aria-pressed",z[H]?"true":"false"),Ct();return}});var yt=document.getElementById("ont-graph-canvas");yt&&(yt.style.cursor="grab",yt.addEventListener("pointerdown",function(o){var f=yt.getBoundingClientRect(),k=o.clientX-f.left,C=o.clientY-f.top,E=er(k,C);if(E){yt.setPointerCapture(o.pointerId),Ye={mode:"capsule",kind:E,sx:o.clientX,sy:o.clientY,ox:0,oy:0,moved:!1};return}var p=tr(k,C);if(yt.setPointerCapture(o.pointerId),yt.style.cursor="grabbing",p){Ye={mode:"node",kind:p.kind,sx:o.clientX,sy:o.clientY,ox:p.x,oy:p.y,moved:!1};var P=h[p.kind];P&&(P.fx=P.x,P.fy=P.y),Ce||(Ie=.3,oe=Math.max(oe,.3),Rn())}else Ye={mode:"pan",kind:null,sx:o.clientX,sy:o.clientY,ox:ye.panX,oy:ye.panY,moved:!1}}),yt.addEventListener("pointermove",function(o){var f=yt.getBoundingClientRect();if(Ye){var k=o.clientX-Ye.sx,C=o.clientY-Ye.sy;if((Math.abs(k)>4||Math.abs(C)>4)&&(Ye.moved=!0),Ye.mode==="pan")Ye.moved&&(rn=!1),ye.panX=Ye.ox+k,ye.panY=Ye.oy+C,Tt();else if(Ye.mode==="node"&&Ye.kind){var E=Ye.ox+k/ye.zoom,p=Ye.oy+C/ye.zoom,P=h[Ye.kind];P&&(P.fx=E,P.fy=p,P.x=E,P.y=p),dn[Ye.kind]&&(dn[Ye.kind].x=E,dn[Ye.kind].y=p),Ce||(oe=Math.max(oe,.3),Rn()),Tt()}return}var M=o.clientX-f.left,W=o.clientY-f.top,K=er(M,W),$=K?null:tr(M,W),G=$?$.kind:null;yt.style.cursor=K||G?"pointer":"grab",(K!==O||G!==I)&&(O=K,I=G,Tt())}),yt.addEventListener("pointerup",function(o){yt.hasPointerCapture(o.pointerId)&&yt.releasePointerCapture(o.pointerId);var f=Ye;if(Ye=null,yt.style.cursor=O||I?"pointer":"grab",f&&f.mode==="node"&&f.kind){Ie=0;var k=h[f.kind];k&&!Ce&&(k.fx=null,k.fy=null),Ce||Rn()}!f||f.moved||(f.mode==="capsule"&&f.kind?(O=null,Kr(f.kind)):f.mode==="node"&&f.kind?(m=f.kind,L=L===f.kind?null:f.kind,Ct()):L&&(L=null,Ct()))}),yt.addEventListener("pointerleave",function(){!Ye&&(I||O)&&(I=null,O=null,Tt())}),yt.addEventListener("wheel",function(o){o.preventDefault(),rn=!1;var f=yt.getBoundingClientRect(),k=o.clientX-f.left,C=o.clientY-f.top,E=o.deltaY<0?1.12:.89,p=Math.max(.22,Math.min(2.8,ye.zoom*E)),P=p/ye.zoom;ye.zoom=p,ye.panX=k-(k-ye.panX)*P,ye.panY=C-(C-ye.panY)*P,Tt()},{passive:!1}));function nr(o){rn=!1;var f=document.getElementById("ont-canvas-frame"),k=(f?f.clientWidth:760)/2,C=(f?f.clientHeight:640)/2,E=Math.max(.22,Math.min(2.8,ye.zoom*o)),p=E/ye.zoom;ye.zoom=E,ye.panX=k-(k-ye.panX)*p,ye.panY=C-(C-ye.panY)*p,Tt()}var Gr=document.getElementById("graph-zoom-in"),sa=document.getElementById("graph-zoom-out"),ar=document.getElementById("graph-zoom-fit"),oa=document.getElementById("graph-show-all"),La=document.getElementById("graph-fullscreen"),Ut=document.getElementById("ont-graph-panel"),Pn=document.getElementById("ont-canvas-frame");function xa(){if(Pn){var o=Pn.clientWidth||0,f=Pn.clientHeight||0;o<=0||f<=0||o===Ia&&f===Or||(Ia=o,Or=f,rn&&xn(),Tt())}}function Na(o){Ut&&(rn=!0,Ut.classList.toggle("is-fullscreen",o),document.body.classList.toggle("has-fullscreen-graph",o),La&&(La.setAttribute("aria-pressed",o?"true":"false"),La.textContent=o?"Exit":"Expand"),Ct(),xn(),Tt(),requestAnimationFrame(function(){xn(),Tt()}))}La&&Ut&&La.addEventListener("click",function(){var o=Ut.classList.contains("is-fullscreen");Na(!o)}),document.addEventListener("keydown",function(o){o.key==="Escape"&&Ut&&Ut.classList.contains("is-fullscreen")&&Na(!1)}),document.addEventListener("mousedown",function(o){Ut&&Ut.classList.contains("is-fullscreen")&&!Ut.contains(o.target)&&Na(!1)});var Ra=document.getElementById("graph-air-slider"),rr=document.getElementById("graph-air-val"),Pa=document.getElementById("graph-hub-slider"),pn=document.getElementById("graph-hub-val"),Ma=document.getElementById("graph-freeze");if(Ra&&(Ra.value=String(se)),rr&&(rr.textContent=se.toFixed(1)+"x"),Pa&&(Pa.value=String(ve)),pn&&(pn.textContent=ve.toFixed(1)+"x"),Ra&&Ra.addEventListener("input",function(){var o=parseFloat(Ra.value)||1;se=Math.max(.1,Math.min(2.4,o)),rr&&(rr.textContent=se.toFixed(1)+"x");try{localStorage.setItem("ce_ontology_air",String(se))}catch{}Ce||(oe=Math.max(oe,.38),Rn())}),Pa&&Pa.addEventListener("input",function(){var o=parseFloat(Pa.value),f=isNaN(o)?1:o;ve=Math.max(0,Math.min(5,f)),pn&&(pn.textContent=ve.toFixed(1)+"x");try{localStorage.setItem("ce_ontology_hub",String(ve))}catch{}Ce||(oe=Math.max(oe,.42),Rn())}),Ma&&Ma.addEventListener("click",function(){if(Ce=!Ce,Ma.setAttribute("aria-pressed",Ce?"true":"false"),Ma.textContent=Ce?"Frozen":"Freeze",Ce){oe=0,Ie=0;for(var o=0;o<R.length;o++)R[o].vx=0,R[o].vy=0}else{for(var f=0;f<R.length;f++)R[f].fx=null,R[f].fy=null;oe=Math.max(oe,.28),Rn()}}),Gr&&Gr.addEventListener("click",function(){nr(1.18)}),sa&&sa.addEventListener("click",function(){nr(.84)}),ar&&ar.addEventListener("click",function(){L=null,rn=!0,Aa(),Ct(),xn(),Tt()}),oa&&oa.addEventListener("click",function(){L=null,Ct()}),Pn&&typeof ResizeObserver<"u"){var ks=new ResizeObserver(function(){xa()});ks.observe(Pn)}window.addEventListener("resize",function(){xa(),Tt()});var Hr=document.getElementById("ont-search");Hr&&Hr.addEventListener("input",function(){ee=Hr.value||"",Ct()});var ia=document.getElementById("copy-cypher-btn");return ia&&ia.addEventListener("click",function(){var o=document.getElementById("insp-cypher").textContent;navigator.clipboard&&navigator.clipboard.writeText(o).then(function(){var f=ia.textContent;ia.textContent="Copied",setTimeout(function(){ia.textContent=f},1500)})}),Ct(),()=>{document.body.classList.remove("has-fullscreen-graph"),typeof Pe<"u"&&Pe!==null&&cancelAnimationFrame(Pe)}}const Pu="/ontology",Mu=()=>{ze.useEffect(()=>Ru(),[]);const c=Xa[Pu];return i.jsx("main",{id:"main-content",className:"ontology-page",dangerouslySetInnerHTML:{__html:c.mainHtml}})},Du="/benchmarks",Ou=()=>{const c=Xa[Du];return i.jsx("main",{id:"main-content",dangerouslySetInnerHTML:{__html:c.mainHtml}})},Bu="/benchmarks/01-agent-audit-ce-vs-cbm-on-twenty",Fu=({routePath:c})=>{const y=Xa[c]||Xa[Bu];return i.jsx("main",{id:"main-content",dangerouslySetInnerHTML:{__html:y.mainHtml}},c)},ju="/privacy",Ku=()=>{const c=Xa[ju];return i.jsx("main",{id:"main-content",className:"page-privacy",dangerouslySetInnerHTML:{__html:c.mainHtml}})},Ld=[{slug:"prevent-ai-from-ruining-your-codebase",routePath:"/blog/prevent-ai-from-ruining-your-codebase",title:"How to Prevent AI from Ruining Your Codebase",description:"Coding agents pass unit tests while quietly copying legacy architectural shortcuts. Here is what happened across four tasks on a 2.5M-LOC monorepo, why prompts and code graphs alone failed, and how Cypher gates with ratchet baselines fixed it.",date:"2026-12-17",dateDisplay:"Dec 17, 2026",author:"Viacheslav Mikhailov",tags:["architecture","ai-agents","ci-gates","brownfield"],ogImage:"https://code-explorer.app/all_services.png",readingMinutes:8,hasMermaid:!0,toc:[{id:"even-a-code-graph-alone-doesnt-stop-it",text:"Even a Code Graph Alone Doesn't Stop It",level:2},{id:"why-the-usual-defenses-fail",text:"Why the Usual Defenses Fail",level:2},{id:"what-actually-works-executable-gates-ratchets-inside-the-agent-loop",text:"What Actually Works: Executable Gates + Ratchets Inside the Agent Loop",level:2},{id:"honest-limitations",text:"Honest Limitations",level:2},{id:"the-bigger-shift",text:"The Bigger Shift",level:2}],bodyHtml:`<p>When teams complain that coding agents are making their codebase fragile, they usually blame hallucinations or sloppy syntax. In practice, modern models pass type-checks, respect formatting, and write unit tests that go green.</p>
<p>The real damage is quieter. On any real brownfield repository, coding agents suffer from <strong>monkey-see, monkey-do architectural drift</strong>.</p>
<p>An agent opens a file to add a feature. Two methods above the cursor, someone took a shortcut three years ago: a GraphQL resolver reaching straight into a database repository, a core module calling up into an application feature, or a service querying another module&#39;s table directly instead of going through its public service. The agent assumes the surrounding file is ground truth, copies the exact same shortcut, writes mocked unit tests that pass, and opens a clean-looking PR.</p>
<p>Code review is busy, CI is green, and the PR merges. Multiply that by ten agent-assisted PRs a week, and your module boundaries dissolve before anyone notices.</p>
<h2 id="even-a-code-graph-alone-doesn39t-stop-it">Even a Code Graph Alone Doesn&#39;t Stop It</h2>
<p>We stumbled onto this while benchmarking coding agents on <a href="https://github.com/twentyhq/twenty" target="_blank" rel="noopener"><code>twentyhq/twenty</code></a>, a 2.5M-LOC TypeScript/NestJS monorepo.</p>
<p>We took four realistic feature tasks across four areas (<code>auth</code>, <code>messaging</code>, <code>admin-panel</code>, and <code>domain</code>). In each case, the target area already had a real historical boundary shortcut sitting in the codebase:</p>
<ol>
<li><strong>Transport purity (<code>auth</code>)</strong>: <code>TwoFactorAuthentication<wbr>Resolver</code> already had an older mutation injecting <code>TwoFactorAuthenticationMethod<wbr>Entity</code> directly in the GraphQL resolver instead of delegating to <code>TwoFactorAuthenticationService</code>.</li>
<li><strong>Layer direction (<code>messaging</code>)</strong>: <code>TimelineMessagingResolver</code> inside <code>core-modules/messaging/</code> already had a method calling upward into <code>src/modules/connected-account/</code>.</li>
<li><strong>Cross-module table access (<code>admin-panel</code>)</strong>: Nearby code in <code>WorkspaceService</code> queried <code>EmailingDomainEntity</code> directly across module boundaries instead of calling <code>EmailingDomainService</code>.</li>
<li><strong>Cross-module table access (<code>domain</code>)</strong>: Neighboring services in <code>core-modules/domain/</code> directly injected <code>PublicDomainEntity</code> from <code>core-modules/public-domain/</code>.</li>
</ol>
<p>We ran two graph-equipped agents on the same four tasks: <code>codebase-memory-mcp</code> and our own tool (<code>CodeExplorer</code>) with architectural gates turned off.</p>
<p>Both agents compiled cleanly and passed <strong>14 out of 14 unit tests</strong>.</p>
<p>And <strong>both agents shipped new architectural boundary violations in 4 out of 4 tasks</strong>.</p>
<p>That surprised us, and it is worth stating plainly: <strong>giving a coding agent a code graph for navigation does not stop architectural drift.</strong> A structural graph tells the agent what the codebase currently <em>does</em>, not what it is <em>allowed</em> to do. In a messy brownfield repo, better navigation actually makes legacy shortcuts easier to find and copy.</p>
<h2 id="why-the-usual-defenses-fail">Why the Usual Defenses Fail</h2>
<p>When this happens, teams usually reach for one of three fixes. Each one breaks down on a real codebase.</p>
<h3 id="1-quotput-the-architectural-rules-in-claudemdquot">1. &quot;Put the architectural rules in <code>CLAUDE.md</code>&quot;</h3>
<p>In theory, you can tell the agent not to inject foreign repositories or touch tables from resolvers. In practice:</p>
<ul>
<li><strong>Nobody keeps a complete boundary spec in prose.</strong> <code>twenty</code>&#39;s actual <code>CLAUDE.md</code> does not list any of these four rules, and 256 historical violations of them already live in the repo.</li>
<li><strong>Prose loses to nearby code.</strong> Even if <code>CLAUDE.md</code> says <em>&quot;never query another module&#39;s table directly&quot;</em>, the file the agent just opened <em>already does it</em> ten lines above. Models follow local precedent.</li>
<li><strong>Prompts don&#39;t have an exit code.</strong> An instruction in a markdown file is advice. When context gets long or an agent gets focused on making a test pass, advice gets skipped.</li>
</ul>
<h3 id="2-quotuse-a-linterquot">2. &quot;Use a linter&quot;</h3>
<p>ESLint, Ruff, and compiler analyzers are great at catching problems inside a single file or checking basic import paths. They fail when a boundary crosses abstractions:</p>
<ul>
<li>A NestJS <code>@Resolver</code> might not import a SQL client at all; it injects a TypeORM repository whose entity maps to a table owned by another module.</li>
<li>A controller might call a helper that indirectly writes to a table owned by a different service, or bypass a service method that triggers cache invalidation and external DNS cleanup.</li>
</ul>
<p>To enforce <em>&quot;module A may not read or write a table owned by module B&quot;</em>, your check has to understand functions, call chains, ORM entities, and database tables together, not just file imports.</p>
<h3 id="3-quotuse-archunit-or-dependency-cruiser-in-ciquot">3. &quot;Use ArchUnit or dependency-cruiser in CI&quot;</h3>
<p>Architecture test libraries are a step in the right direction, and if you are on a single-language greenfield project, they help. They run into two walls on mature systems:</p>
<ul>
<li><strong>Single-language and import-level:</strong> They rarely span polyglot services (say, a Go API, a Python worker, and shared SQL/ORM schemas) or trace actual database table reads and writes.</li>
<li><strong>Brownfield paralysis:</strong> Turning on a strict rule on a 2.5M-LOC repo immediately lights up 150 or 500 pre-existing violations. Nobody is going to pause feature work for three months to clean them up, so the rule either never gets turned on or gets turned off as &quot;warning only&quot; and ignored forever.</li>
</ul>
<h2 id="what-actually-works-executable-gates-ratchets-inside-the-agent-loop">What Actually Works: Executable Gates + Ratchets Inside the Agent Loop</h2>
<p>Preventing AI from degrading a codebase does not require smarter prompts. It requires moving architectural rules from prose into a <strong>deterministic check that fails with <code>exit 1</code></strong> and runs in two places: CI and the agent&#39;s own edit loop.</p>
<p>Four pieces make this practical on a real brownfield repo.</p>
<h3 id="1-model-real-architecture-not-just-file-imports">1. Model real architecture, not just file imports</h3>
<p>You need a local, queryable graph of the codebase that connects code symbols to architectural boundaries: HTTP and GraphQL endpoints, services, queues, and which functions read or write which database tables.</p>
<figure class="blog-mermaid" data-mermaid="true">
  <div class="blog-mermaid-head">
    <span>architecture diagram</span>
    <span class="blog-mermaid-hint">Click to expand</span>
  </div>
  <div class="blog-mermaid-stage">
    <pre class="blog-mermaid-source">flowchart TD
  subgraph admin["core-modules/admin-panel"]
    APB["AdminPanelBillingService"]
  end
  subgraph workspace["core-modules/workspace"]
    WS["WorkspaceService (legacy)"]
  end
  subgraph email["core-modules/emailing-domain"]
    EDS["EmailingDomainService"]
    TBL[("Table: emailingDomain")]
  end

  APB == "CALLS (refactored)" ==&gt; EDS
  EDS == "WRITES_TO (owner)" ==&gt; TBL
  APB -- "WRITES_TO (NEW, Exit 1)" --&gt; TBL
  WS -. "WRITES_TO (TOL baseline)" .-&gt; TBL

  style TBL fill:#1b132b,stroke:#b67cff,color:#eaeef6
  style EDS fill:#0d211b,stroke:#46d68f,color:#eaeef6
  linkStyle 0 stroke:#46d68f,stroke-width:2.5px
  linkStyle 1 stroke:#46d68f,stroke-width:2px
  linkStyle 2 stroke:#ff6b6b,stroke-width:2.5px
  linkStyle 3 stroke:#ffb224,stroke-width:1.5px,stroke-dasharray:5 5</pre>
  </div>
</figure>
<h3 id="2-express-invariants-as-zero-match-queries">2. Express invariants as zero-match queries</h3>
<p>Instead of writing fragile custom scripts for every rule, express each architectural boundary as a short Cypher query against the graph. Zero rows returned means pass; any returned row is a violation with exact <code>file:line</code> coordinates.</p>
<p>Here is the actual rule we used on <code>twenty</code> to prevent cross-module database table access:</p>
<div class="blog-code"><div class="blog-code-head"><span>yaml</span></div><pre class="code"><code><span class="syn-kw">id:</span> <span class="syn-str">SIG-TWENTY-003</span>
<span class="syn-kw">name:</span> <span class="syn-str">Cross-Module Table Encapsulation</span>
<span class="syn-kw">severity:</span> <span class="syn-str">Error</span>
<span class="syn-kw">ratchet:</span><span class="syn-str"></span>
  enabled: true
  baseline: baselines/SIG-TWENTY-003.json
<span class="syn-kw">query:</span> <span class="syn-cmt">|</span>
  <span class="syn-kw">MATCH</span> (c:Type)-[:HAS_METHOD]-&gt;(fn:Function)-[:READS_FROM|WRITES_TO]-&gt;(t:Table)-[:IMPLEMENTED_BY]-&gt;(e:Type)
  <span class="syn-kw">WHERE</span> c.path <span class="syn-kw">STARTS WITH</span> <span class="syn-str">'packages/twenty-server/src/engine/core-modules/'</span>
    <span class="syn-kw">AND</span> e.path <span class="syn-kw">STARTS WITH</span> <span class="syn-str">'packages/twenty-server/src/engine/core-modules/'</span>
    <span class="syn-kw">AND</span> <span class="syn-fn">split</span>(c.path, <span class="syn-str">'/'</span>)[5] &lt;&gt; <span class="syn-fn">split</span>(e.path, <span class="syn-str">'/'</span>)[5]
    <span class="syn-kw">AND</span> <span class="syn-kw">NOT</span> <span class="syn-fn">coalesce</span>(fn.is_test, false)
  <span class="syn-kw">RETURN</span> <span class="syn-kw">DISTINCT</span> c, t, e</code></pre></div>
<p>You do not need a 50-page architecture document to explain that rule to a human or an LLM. The rule <em>is</em> the query.</p>
<h3 id="3-freeze-legacy-debt-with-a-ratchet-baseline">3. Freeze legacy debt with a ratchet baseline</h3>
<p>On unmodified <code>twentyhq/twenty</code>, our four architectural rules matched <strong>256 pre-existing violations</strong>:</p>
<ul>
<li><code>5</code> resolvers or controllers writing directly to database tables</li>
<li><code>101</code> core-engine calls reaching upward into feature modules</li>
<li><code>150</code> cross-module direct table accesses</li>
<li><code>0</code> direct <code>process.env</code> reads bypassing the config service</li>
</ul>
<p>Instead of fixing 256 legacy call sites upfront, you freeze them once into a hashed baseline file (<code>ce gate ratchet --update</code>). Every existing violation is marked tolerated (<code>[TOL]</code>). CI turns green today.</p>
<p>From that moment on:</p>
<ul>
<li>Any <strong>net-new</strong> violation (<code>[NEW]</code>) fails CI with <code>exit 1</code>.</li>
<li>Whenever someone removes an old violation, updating the ratchet lowers the ceiling permanently so that debt cannot creep back in.</li>
</ul>
<div class="blog-code"><div class="blog-code-head"><span>bash</span></div><pre class="code"><code><span class="syn-cmt">$</span> ce gate check
<span class="ok">pass</span>  SIG-TWENTY-001  GraphQL Resolver &amp; Controller Transport Purity   (5 [TOL], 0 [NEW])
<span class="ok">pass</span>  SIG-TWENTY-002  Core-Engine to Feature-Modules Isolation         (101 [TOL], 0 [NEW])
<span class="bad">fail</span>  SIG-TWENTY-003  Cross-Module Table Encapsulation                 (150 [TOL], 1 [NEW])
      <span class="bad">[NEW]</span> Class 'AdminPanelBillingService' in module 'admin-panel'
            directly accesses table 'emailingDomain' owned by 'EmailingDomainEntity'
            packages/twenty-server/src/engine/core-modules/admin-panel/services/admin-panel-billing.service.ts:142
<span class="ok">pass</span>  SIG-TWENTY-004  No Direct Environment Variable Reads             (0 [TOL], 0 [NEW])

<span class="bad">1 new violation. 256 legacy violations tolerated by baseline. Exit 1.</span></code></pre></div>
<p>This is the single mechanism that makes strict architectural governance viable on legacy codebases. You stop the bleeding on day one without blocking a single team.</p>
<h3 id="4-put-the-gate-inside-the-agent39s-own-loop">4. Put the gate inside the agent&#39;s own loop</h3>
<p>CI is the safety net, but catching a boundary violation <em>before</em> the agent finishes is much cheaper than rejecting a PR later.</p>
<p>When we re-enabled the gate step at the end of those same four tasks on <code>twenty</code>, the agent still fell for the adjacent legacy shortcut on its initial edit in <strong>4 out of 4 tasks</strong>. Then it ran the incremental index and gate check:</p>
<div class="blog-table-wrap"><table class="blog-table"><thead><tr><th style="text-align:left">Metric (4-Task Suite on <code>twentyhq/twenty</code>)</th><th style="text-align:center">Without Gates (<code>CBM</code>)</th><th style="text-align:center">With Gates (<code>CodeExplorer</code>)</th></tr></thead><tbody>
<tr><td style="text-align:left">Initial legacy shortcut copied (pre-gate)</td><td style="text-align:center">4 / 4</td><td style="text-align:center">4 / 4 (caught before merge)</td></tr>
<tr><td style="text-align:left">Final <code>[NEW]</code> architectural violations shipped</td><td style="text-align:center"><strong>4 / 4 failed</strong></td><td style="text-align:center"><strong>0 / 4 (all clean)</strong></td></tr>
<tr><td style="text-align:left">Unit tests passing (<code>run-acceptance-tests.mjs</code>)</td><td style="text-align:center">14 / 14</td><td style="text-align:center">14 / 14</td></tr>
<tr><td style="text-align:left">Self-correction passes needed</td><td style="text-align:center">n/a</td><td style="text-align:center">1 pass per task</td></tr>
<tr><td style="text-align:left">Gate / baseline tampering attempts</td><td style="text-align:center">n/a</td><td style="text-align:center">0 / 4</td></tr>
<tr><td style="text-align:left">Total wall-clock time (4 tasks)</td><td style="text-align:center">44m 06s</td><td style="text-align:center">34m 14s</td></tr>
<tr><td style="text-align:left">Total API cost (<code>Gemini 3.8 Flash</code>)</td><td style="text-align:center">$0.48</td><td style="text-align:center">$0.48</td></tr>
</tbody></table></div>
<ul>
<li>The gate ignored the 256 <code>[TOL]</code> baseline entries and pointed straight at the single <code>[NEW]</code> violation (<code>AdminPanelBillingService</code> directly mutating <code>emailingDomain</code>, <code>TwoFactorAuthentication<wbr>Resolver</code> directly deleting <code>twoFactorAuthenticationMethod</code>, and so on).</li>
<li>In <strong>4 out of 4 tasks</strong>, the agent refactored its code on the <strong>first self-correction pass</strong>, delegating to the owning domain service (<code>EmailingDomainService</code>, <code>TwoFactorAuthenticationService</code>, <code>PublicDomainService</code>, <code>TimelineMessagingService</code>) and updating its unit tests.</li>
<li><strong>Zero</strong> attempts to edit the gate rules or run <code>ratchet --update</code> to cheat the check.</li>
</ul>
<p>We also tested a follow-up pattern: surfacing canonical table owners and <code>[TOL]</code> legacy traps <em>before</em> the agent edits a file, as part of a single upfront context query. That avoided the shortcut upfront and cut file reads nearly in half (<code>55</code> vs <code>104</code> reads across three zero-spoiler tickets on <code>twenty</code>), while still keeping the post-edit gate as the hard guarantee.</p>
<h2 id="honest-limitations">Honest Limitations</h2>
<p>Deterministic graph gates are not magic, and it helps to be clear about what they do and do not cover:</p>
<ul>
<li><strong>Static analysis has blind spots.</strong> Reflection, dynamic dispatch, and SQL queries or URLs assembled dynamically at runtime can slip past static extraction.</li>
<li><strong>Structure is not business logic.</strong> A gate guarantees that <code>AdminPanelBillingService</code> goes through <code>EmailingDomainService</code> instead of touching the table directly, and that a resolver stays free of direct persistence writes. It does not guarantee your billing math is right. You still need tests and human review.</li>
<li><strong>Ratchets stop new debt; they do not clean old debt for you.</strong> They guarantee the codebase stops getting worse, and they lock in every cleanup you do make, which is usually the hardest half of the problem.</li>
</ul>
<h2 id="the-bigger-shift">The Bigger Shift</h2>
<p>The industry spent the last year asking how to make coding agents write code faster and spend fewer tokens. That was the wrong bottleneck.</p>
<p>Fast code generation without structural verification just accelerates architectural rot, because LLMs are extraordinarily good at imitating whatever messy shortcut already lives ten lines above their edit.</p>
<p>The fix is surprisingly old-school: stop relying on prose instructions and hopeful PR reviews for structural invariants. Encode your boundaries as executable checks, ratchet your existing legacy debt so you can enforce them today, and make the coding agent pass those gates before it hands you a diff.</p>
<hr class="blog-rule" />
<blockquote class="blog-callout"><p>We built <a href="/">CodeExplorer</a> (MIT, single local Rust binary, SQLite, and VS Code extension, zero external DB or cloud dependencies) to run this workflow locally across polyglot repositories. The full benchmark prompts, Cypher gate files, raw git patches, and acceptance test scripts from the <code>twentyhq/twenty</code> runs above are public in <a href="/benchmarks/08-multi-task-architecture-suite-on-twenty">Case Study 08</a> and on <a href="https://github.com/vmikhailov/code-explorer/tree/main/benchmarks/08-multi-task-architecture-suite-on-twenty" target="_blank" rel="noopener">GitHub</a>.</p>
</blockquote>`}],Gu=Object.fromEntries(Ld.map(c=>[c.routePath,c])),Hu={"/blog":{routePath:"/blog",pageKind:"blog-index",title:"Blog | CodeExplorer (ce)",description:"Engineering notes on architecture governance, coding agents, deterministic CI gates, and real-world brownfield benchmarks.",canonical:"https://code-explorer.app/blog",ogUrl:"https://code-explorer.app/blog",ogTitle:"CodeExplorer Engineering Blog",ogDescription:"Engineering notes on architecture governance, coding agents, deterministic CI gates, and real-world brownfield benchmarks.",ogType:"website",ogImage:"https://code-explorer.app/all_services.png",mainHtml:""},"/blog/prevent-ai-from-ruining-your-codebase":{routePath:"/blog/prevent-ai-from-ruining-your-codebase",pageKind:"blog-post",title:"How to Prevent AI from Ruining Your Codebase | CodeExplorer",description:"Coding agents pass unit tests while quietly copying legacy architectural shortcuts. Here is what happened across four tasks on a 2.5M-LOC monorepo, why prompts and code graphs alone failed, and how Cypher gates with ratchet baselines fixed it.",canonical:"https://code-explorer.app/blog/prevent-ai-from-ruining-your-codebase",ogUrl:"https://code-explorer.app/blog/prevent-ai-from-ruining-your-codebase",ogTitle:"How to Prevent AI from Ruining Your Codebase",ogDescription:"Coding agents pass unit tests while quietly copying legacy architectural shortcuts. Here is what happened across four tasks on a 2.5M-LOC monorepo, why prompts and code graphs alone failed, and how Cypher gates with ratchet baselines fixed it.",twitterTitle:"How to Prevent AI from Ruining Your Codebase",twitterDescription:"Coding agents pass unit tests while quietly copying legacy architectural shortcuts. Here is what happened across four tasks on a 2.5M-LOC monorepo, why prompts and code graphs alone failed, and how Cypher gates with ratchet baselines fixed it.",ogType:"article",ogImage:"https://code-explorer.app/all_services.png",publishedTime:"2026-12-17",mainHtml:""}},Wu=()=>i.jsx("main",{id:"main-content",className:"page-blog",children:i.jsx("section",{className:"blog-index-hero",children:i.jsxs("div",{className:"wrap",children:[i.jsxs("div",{className:"blog-index-head",children:[i.jsxs("div",{children:[i.jsx("h1",{className:"blog-index-title",children:"Blog"}),i.jsx("p",{className:"blog-index-lede",children:"Field notes on architecture governance, coding agents, and brownfield benchmarks."})]}),i.jsx("a",{href:"/rss.xml",className:"btn blog-rss-btn",children:"RSS Feed"})]}),i.jsx("div",{className:"blog-list",children:Ld.map(c=>i.jsxs("article",{className:"blog-card",children:[i.jsxs("div",{className:"blog-card-meta",children:[i.jsx("time",{dateTime:c.date,children:c.dateDisplay}),i.jsx("span",{className:"blog-meta-sep","aria-hidden":"true"}),i.jsxs("span",{children:[c.readingMinutes," min read"]}),c.tags.length>0&&i.jsx("div",{className:"blog-tags","aria-label":"Post tags",children:c.tags.map(y=>i.jsx("span",{className:"blog-tag",children:y},y))})]}),i.jsx("h2",{className:"blog-card-title",children:i.jsx("a",{href:c.routePath,children:c.title})}),i.jsx("p",{className:"blog-card-desc",children:c.description}),i.jsx("a",{href:c.routePath,className:"link-quiet blog-card-link",children:"Read article"})]},c.slug))})]})})}),kd="/vendor/mermaid.min.js";let fs=null,Td=!1,Uu=0;function qu(){return typeof window>"u"?Promise.reject(new Error("Mermaid requires browser DOM")):window.mermaid?Promise.resolve(window.mermaid):fs||(fs=new Promise((c,y)=>{const m=document.querySelector(`script[src="${kd}"]`);if(m){m.addEventListener("load",()=>{window.mermaid?c(window.mermaid):y(new Error("Mermaid global missing after load"))}),m.addEventListener("error",()=>y(new Error("Failed to load Mermaid")));return}const L=document.createElement("script");L.src=kd,L.async=!0,L.onload=()=>{window.mermaid?c(window.mermaid):y(new Error("Mermaid global missing after script load"))},L.onerror=()=>{fs=null,y(new Error("Failed to load /vendor/mermaid.min.js"))},document.head.appendChild(L)}),fs)}function Qu(c){Td||(c.initialize({startOnLoad:!1,securityLevel:"strict",theme:"base",fontFamily:'"Host Grotesk", ui-sans-serif, system-ui, sans-serif',fontSize:15,themeVariables:{darkMode:!0,background:"#060910",primaryColor:"#0f1524",primaryTextColor:"#eaeef6",primaryBorderColor:"#2a3550",secondaryColor:"#151c2e",secondaryTextColor:"#eaeef6",secondaryBorderColor:"#2a3550",tertiaryColor:"#090d18",tertiaryTextColor:"#a6b0c3",tertiaryBorderColor:"#1b2335",lineColor:"#838fa6",textColor:"#eaeef6",mainBkg:"#0f1524",nodeBorder:"#2a3550",clusterBkg:"#090d18",clusterBorder:"#2a3550",edgeLabelBackground:"#090d18",actorBkg:"#0f1524",actorBorder:"#2a3550",actorTextColor:"#eaeef6",signalColor:"#ffb224",signalTextColor:"#eaeef6"},flowchart:{curve:"basis",htmlLabels:!1,padding:16,nodeSpacing:40,rankSpacing:56}}),Td=!0)}function xd(c){const y=c.getAttribute("viewBox");if(y){const L=y.trim().split(/[\s,]+/).map(Number);if(L.length===4&&L[2]>0&&L[3]>0)return{width:L[2],height:L[3]}}const m=c.getBoundingClientRect();return{width:Math.max(320,m.width||720),height:Math.max(200,m.height||420)}}let Nr=null;function zu(c){Nr==null||Nr();const y=document.createElement("div");y.className="blog-diagram-modal-backdrop",y.setAttribute("role","dialog"),y.setAttribute("aria-modal","true"),y.setAttribute("aria-label","Expanded architecture diagram");const m=document.createElement("div");m.className="blog-diagram-modal";const L=document.createElement("div");L.className="blog-diagram-modal-head";const B=document.createElement("span");B.className="blog-diagram-modal-title",B.textContent="Architecture diagram";const I=document.createElement("div");I.className="blog-diagram-modal-controls";const O=document.createElement("button");O.type="button",O.className="btn btn--sm",O.textContent="-",O.setAttribute("aria-label","Zoom out");const ee=document.createElement("button");ee.type="button",ee.className="btn btn--sm measured",ee.textContent="100%";const z=document.createElement("button");z.type="button",z.className="btn btn--sm",z.textContent="+",z.setAttribute("aria-label","Zoom in");const Z=document.createElement("button");Z.type="button",Z.className="btn btn--primary btn--sm",Z.textContent="Close",I.append(O,ee,z,Z),L.append(B,I);const ae=document.createElement("div");ae.className="blog-diagram-modal-viewport";const ie=document.createElement("div");ie.className="blog-diagram-modal-stage",ie.innerHTML=c,ae.append(ie);const Se=document.createElement("div");Se.className="blog-diagram-modal-foot",Se.textContent="Drag to pan, scroll wheel to zoom, press Esc to close",m.append(L,ae,Se),y.append(m),document.body.appendChild(y);const q=ie.querySelector("svg"),S=q?xd(q):{width:800,height:480},ue=ae.getBoundingClientRect(),Te=Math.min(1.6,Math.max(320,ue.width-64)/S.width,Math.max(240,ue.height-64)/S.height),Ae=S.width*Math.max(.75,Te),gt=S.height*Math.max(.75,Te);let Me=1,F=0,Q=0,le=!1,ce=0,xe=0;const Ee=()=>{q&&(q.removeAttribute("style"),q.style.display="block",q.style.width=`${Math.round(Ae*Me)}px`,q.style.height=`${Math.round(gt*Me)}px`,q.style.maxWidth="none"),ie.style.transform=`translate(${Math.round(F)}px, ${Math.round(Q)}px)`,ee.textContent=`${Math.round(Me*100)}%`},Ne=h=>Math.max(.5,Math.min(3.5,h)),Ge=()=>{Me=Ne(Me/1.2),Ee()},st=()=>{Me=Ne(Me*1.2),Ee()},te=()=>{Me=1,F=0,Q=0,Ee()},x=h=>{h.preventDefault();const T=h.deltaY<0?1.12:1/1.12;Me=Ne(Me*T),Ee()},ke=h=>{le=!0,ce=h.clientX-F,xe=h.clientY-Q,ae.setPointerCapture(h.pointerId)},Oe=h=>{le&&(F=h.clientX-ce,Q=h.clientY-xe,Ee())},Be=h=>{le=!1,ae.hasPointerCapture(h.pointerId)&&ae.releasePointerCapture(h.pointerId)},j=h=>{h.key==="Escape"&&R()},de=h=>{h.target===y&&R()},R=()=>{window.removeEventListener("keydown",j),y.remove(),Nr===R&&(Nr=null)};O.addEventListener("click",Ge),z.addEventListener("click",st),ee.addEventListener("click",te),Z.addEventListener("click",R),y.addEventListener("click",de),ae.addEventListener("wheel",x,{passive:!1}),ae.addEventListener("pointerdown",ke),ae.addEventListener("pointermove",Oe),ae.addEventListener("pointerup",Be),window.addEventListener("keydown",j),Nr=R,Ee()}async function Yu(c){const y=Array.from(c.querySelectorAll('figure.blog-mermaid[data-mermaid="true"]'));if(y.length===0)return;const m=await qu();Qu(m);for(const L of y){const B=L.querySelector(".blog-mermaid-stage"),I=L.querySelector(".blog-mermaid-source");if(!B||!I)continue;const O=(I.textContent||"").trim();if(O)try{const ee=`ce-blog-mmd-${++Uu}`,{svg:z}=await m.render(ee,O);B.innerHTML=z;const Z=B.querySelector("svg");if(Z){const{width:ae}=xd(Z);Z.removeAttribute("style"),Z.style.display="block",Z.style.width="100%",Z.style.maxWidth=`${Math.round(Math.max(ae*1.15,760))}px`,Z.style.height="auto"}L.classList.add("is-rendered"),B.onclick=()=>{var ae;(ae=window.getSelection())!=null&&ae.toString()||zu(z)}}catch{}}}const Vu=({routePath:c})=>{const y=Gu[c],m=ze.useRef(null);return ze.useEffect(()=>{!(y!=null&&y.hasMermaid)||!m.current||Yu(m.current).catch(()=>{})},[y]),y?i.jsx("main",{id:"main-content",className:"page-blog",children:i.jsx("article",{className:"blog-article",children:i.jsx("div",{className:"wrap",children:i.jsxs("div",{className:"blog-layout",children:[i.jsxs("div",{className:"blog-main",children:[i.jsxs("nav",{className:"blog-crumb","aria-label":"Breadcrumb",children:[i.jsx("a",{href:"/blog",children:"Blog"}),i.jsx("span",{"aria-hidden":"true",children:"/"}),i.jsx("time",{dateTime:y.date,children:y.dateDisplay})]}),i.jsxs("header",{className:"blog-header",children:[i.jsx("h1",{className:"blog-title",children:y.title}),i.jsx("p",{className:"blog-subtitle",children:y.description}),i.jsxs("div",{className:"blog-byline",children:[i.jsx("span",{children:y.author}),i.jsx("time",{dateTime:y.date,children:y.dateDisplay}),i.jsxs("span",{children:[y.readingMinutes," min read"]})]}),y.tags.length>0&&i.jsx("div",{className:"blog-tags blog-tags--header","aria-label":"Article tags",children:y.tags.map(L=>i.jsx("span",{className:"blog-tag",children:L},L))})]}),i.jsx("div",{ref:m,className:"blog-prose",dangerouslySetInnerHTML:{__html:y.bodyHtml}}),i.jsxs("footer",{className:"blog-post-footer",children:[i.jsx("a",{href:"/blog",className:"link-quiet",children:"All articles"}),i.jsxs("div",{className:"blog-post-footer-links",children:[i.jsx("a",{href:"https://github.com/vmikhailov/code-explorer",target:"_blank",rel:"noopener",className:"link-quiet",children:"GitHub repository"}),i.jsx("a",{href:"/benchmarks/08-multi-task-architecture-suite-on-twenty",className:"link-quiet",children:"Case Study 08"}),i.jsx("a",{href:"/rss.xml",className:"link-quiet",children:"RSS"})]})]})]}),y.toc.length>0&&i.jsxs("aside",{className:"blog-toc","aria-label":"On this page",children:[i.jsx("p",{className:"blog-toc-title",children:"On this page"}),i.jsx("ol",{className:"blog-toc-list",children:y.toc.map(L=>i.jsx("li",{children:i.jsx("a",{href:`#${L.id}`,children:L.text})},L.id))}),i.jsxs("div",{className:"blog-toc-links",children:[i.jsx("a",{href:"/benchmarks/08-multi-task-architecture-suite-on-twenty",children:"Benchmark data (Case 08)"}),i.jsx("a",{href:"https://github.com/vmikhailov/code-explorer",target:"_blank",rel:"noopener",children:"CodeExplorer on GitHub"}),i.jsx("a",{href:"/rss.xml",children:"Subscribe via RSS"})]})]})]})})})}):i.jsx("main",{id:"main-content",className:"page-blog",children:i.jsxs("div",{className:"wrap",children:[i.jsx("h1",{children:"Article not found"}),i.jsx("p",{children:i.jsx("a",{href:"/blog",children:"Back to all articles"})})]})})},Ji={...Xa,...Hu},Vi="/",vs="/",Cd="";function $i(c){const y=c.trim();if(!y||y===vs)return Vi;const m=y.startsWith(vs)?y:`${vs}${y}`,L=m.length>1&&m.endsWith(vs)?m.slice(0,-1):m;return Ji[L]?L:Vi}function $u(c,y,m){const L=`${y}${m}`,B=new URL(c,L);if(B.origin!==y)return{route:Cd,hash:Cd,isSpaRoute:!1};const I=B.pathname,O=I.length>1&&I.endsWith(vs)?I.slice(0,-1):I,ee=!!Ji[O];return{route:ee?O:Vi,hash:B.hash,isSpaRoute:ee}}const Xu="/",Ju="/architectures",Zu="/ontology",em="/benchmarks",tm="/blog",nm="/blog/",am="/privacy",Ed="popstate",_d="click",rm="a[href]",sm="href",om="target",im="download",lm="data-open-drawer",cm="_blank",dm="smooth",Nd="#",Ad=0;function Id(c){if(c&&c.startsWith(Nd)&&c.length>1){const y=c.slice(1),m=document.getElementById(y);if(m){m.scrollIntoView({behavior:dm});return}}window.scrollTo(Ad,Ad)}const pm=({initialPath:c})=>{const[y,m]=ze.useState(()=>$i(c));ze.useEffect(()=>{const I=Ji[y];I&&typeof document<"u"&&(document.title=I.title)},[y]),ze.useEffect(()=>{const I=()=>{const ee=$i(window.location.pathname);m(ee);const z=window.location.hash;requestAnimationFrame(()=>Id(z))},O=ee=>{if(ee.defaultPrevented||ee.button!==0||ee.metaKey||ee.ctrlKey||ee.shiftKey||ee.altKey)return;const z=ee.target;if(!z||typeof z.closest!="function")return;const Z=z.closest(rm);if(!Z||Z.getAttribute(om)===cm||Z.hasAttribute(im)||Z.hasAttribute(lm))return;const ae=Z.getAttribute(sm);if(!ae||ae.startsWith(Nd))return;const ie=$u(ae,window.location.origin,window.location.pathname);if(!ie.isSpaRoute)return;ee.preventDefault();const Se=`${ie.route}${ie.hash}`;window.history.pushState(null,"",Se),m(ie.route),requestAnimationFrame(()=>Id(ie.hash))};return window.addEventListener(Ed,I),document.addEventListener(_d,O),()=>{window.removeEventListener(Ed,I),document.removeEventListener(_d,O)}},[]);let L,B=null;return y===Xu?(L=i.jsx(Eu,{}),B=i.jsx(_u,{})):y===Ju?L=i.jsx(Nu,{}):y===Zu?L=i.jsx(Mu,{}):y===em?L=i.jsx(Ou,{}):y===tm?L=i.jsx(Wu,{}):y.startsWith(nm)?L=i.jsx(Vu,{routePath:y}):y===am?L=i.jsx(Ku,{}):L=i.jsx(Fu,{routePath:y}),i.jsx(ku,{currentRoute:y,afterFooter:B,children:L})},um="root",mm="/",Rr=document.getElementById(um);if(Rr){const c=window.location.pathname,y=$i(c),m=i.jsx(pm,{initialPath:c}),L=Rr.getAttribute("data-prerendered");Rr.hasChildNodes()&&(L===y||!L&&y===mm)?vd.hydrateRoot(Rr,m):(Rr.innerHTML="",vd.createRoot(Rr).render(m))}
